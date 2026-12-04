use dcpu32_gdi::{font::RasterFont, BrushHandle, ColorRef, DeviceProfile, Gdi, Object};
use dcpu32_win_user::*;

#[test]
fn icon_area_row_uses_window_origin_and_clipping_and_releases_dc_on_error() {
    let mut user = User::new(100, 80);
    let class = user
        .register_class(b"Icon area", Class { procedure: User::def_window_proc })
        .unwrap();
    let area = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(10, 12, 80, 72),
            title: b"",
            visible: true,
        })
        .unwrap();
    user.create_popup_window(
        WindowSpec {
            class,
            parent: None,
            rect: Rect::new(25, 16, 40, 35),
            title: b"",
            visible: true,
        },
        None,
    )
    .unwrap();

    let mut pixels = vec![0; 100 * 80];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(100, 80, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let row_height = 34;
    let deleted = gdi.create_solid_brush(ColorRef::WHITE).unwrap();
    gdi.delete_object(Object::Brush(deleted)).unwrap();
    for _ in 0..6 {
        assert_eq!(
            user.paint_icon_area_row(area, row_height, deleted, &mut gdi, display),
            Err(Error::Graphics(dcpu32_gdi::Error::InvalidHandle)),
        );
    }
    user.paint_icon_area_row(area, row_height, BrushHandle::WHITE, &mut gdi, display)
        .unwrap();
    for y in 0..80 {
        for x in 0..100 {
            let point = Point::new(x, y);
            let color = if Rect::new(10, 12, 80, 46).contains(point)
                && !Rect::new(25, 16, 40, 35).contains(point)
            {
                ColorRef::WHITE
            } else {
                ColorRef::BLACK
            };
            assert_eq!(gdi.get_pixel(display, point), Ok(color), "{point:?}");
        }
    }
}

#[test]
fn display_icon_layout_paints_the_new_top_row_without_waiting_for_wm_paint() {
    let mut user = User::new(160, 140);
    let class = user.register_class(b"Icon band", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(4, 5, 65, 50),
        title: b"",
        visible: false,
    }).unwrap();
    user.create_popup_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(112, 84, 138, 108),
        title: b"",
        visible: true,
    }, None).unwrap();
    let background = ColorRef::rgb(104, 45, 80);
    user.set_sys_colors(&[(COLOR_BACKGROUND, background)]).unwrap();
    let mut pixels = vec![0; 160 * 140];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(160, 140, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();

    user.show_window_mode_on_display(window, ShowWindowMode::IconSlot(2), &mut gdi, display).unwrap();
    assert_eq!(user.icon_band_height(), 56);
    assert!(user.take_icon_band_resize());
    assert_eq!(gdi.get_pixel(display, Point::new(100, 84)), Ok(background));
    assert_eq!(gdi.get_pixel(display, Point::new(120, 84)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(display, Point::new(20, 84)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(display, Point::new(100, 112)), Ok(ColorRef::BLACK));
    assert!(user.get_update_rect(WindowHandle::DESKTOP).unwrap().is_some());

    let released = Point::new(100, 84);
    gdi.set_pixel(display, released, ColorRef::WHITE).unwrap();
    user.dispatch_message_on_display(Message::window(window, WM_SYSCOMMAND, SC_ICON, 0), &mut gdi, display).unwrap();
    assert_eq!(user.icon_band_height(), 28);
    assert!(user.take_icon_band_resize());
    assert_eq!(gdi.get_pixel(display, released), Ok(background));
    assert_eq!(gdi.get_pixel(display, Point::new(100, 112)), Ok(background));
    assert_eq!(gdi.get_pixel(display, Point::new(120, 84)), Ok(ColorRef::BLACK));

    user.show_window_mode_on_display(window, ShowWindowMode::IconSlot(2), &mut gdi, display).unwrap();
    assert!(user.take_icon_band_resize());
    gdi.set_pixel(display, released, ColorRef::WHITE).unwrap();
    let former_row = Point::new(100, 112);
    gdi.set_pixel(display, former_row, ColorRef::WHITE).unwrap();
    user.dispatch_message_on_display(Message::window(window, WM_CLOSE, 0, 0), &mut gdi, display).unwrap();
    assert_eq!(user.icon_band_height(), 0);
    assert!(user.take_icon_band_resize());
    assert_eq!(gdi.get_pixel(display, former_row), Ok(background));
    assert_eq!(gdi.get_pixel(display, released), Ok(background));
    assert_eq!(gdi.get_pixel(display, Point::new(120, 84)), Ok(ColorRef::BLACK));
}

#[test]
fn immediate_icon_slot_paint_is_clipped_and_keeps_pending_damage() {
    let mut user = User::new(180, 90);
    let class = user.register_class(b"Icon slot", Class { procedure: User::def_window_proc }).unwrap();
    let owner = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(10, 5, 65, 50),
        title: b"",
        visible: true,
    }).unwrap();
    user.show_window_mode(owner, ShowWindowMode::IconSlot(2)).unwrap();
    let icon = user.get_window_rect(owner).unwrap();
    let lower = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(10, 5, 65, 50),
        title: b"",
        visible: true,
    }).unwrap();
    user.show_window_mode(lower, ShowWindowMode::IconSlot(0)).unwrap();

    let mut pixels = vec![0; 180 * 90];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(180, 90, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(display, font).unwrap();
    let cover = user.show_icon_name(lower, b"AB", &gdi, display).unwrap();
    let label = user.get_window_rect(cover).unwrap();
    let covered = Point::new(label.left, label.top);
    assert!(icon.contains(covered));
    let visible = Point::new(icon.left, covered.y);
    let background = ColorRef::rgb(120, 45, 80);
    user.set_sys_colors(&[(COLOR_BACKGROUND, background)]).unwrap();
    let damage = user.get_update_rect(owner).unwrap();
    assert!(damage.is_some());
    assert_eq!(user.repaint_icon_slot(cover, false, &mut gdi, display), Ok(false));
    assert_eq!(user.repaint_icon_slot(owner, true, &mut gdi, display), Ok(true));
    assert_eq!(gdi.get_pixel(display, visible), Ok(background));
    assert_eq!(gdi.get_pixel(display, covered), Ok(ColorRef::BLACK));
    assert_eq!(user.repaint_icon_slot(owner, false, &mut gdi, display), Ok(true));
    assert_eq!(gdi.get_pixel(display, visible), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, covered), Ok(ColorRef::BLACK));
    assert_eq!(user.get_update_rect(owner), Ok(damage));
    assert_eq!(gdi.dc_origin(display), Ok(Point::default()));
}

#[test]
fn hercules_icon_slot_uses_the_same_screen_aligned_dither_as_the_desktop() {
    let mut user = User::new(720, 347);
    let class = user.register_class(b"Icon slot", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(10, 5, 65, 50),
        title: b"",
        visible: true,
    }).unwrap();
    user.close_window(window).unwrap();
    let icon = user.get_window_rect(window).unwrap();

    let mut pixels = vec![0; 720 * 348];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(720, 348, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::Hercules, bitmap).unwrap();
    let saved_origin = Point::new(3, 5);
    gdi.set_brush_origin(display, saved_origin).unwrap();
    user.set_sys_colors(&[(COLOR_BACKGROUND, ColorRef::rgb(64, 64, 64))]).unwrap();
    user.paint(WindowHandle::DESKTOP, &mut gdi, display, |_, _, _| Ok(())).unwrap();
    assert_eq!(user.repaint_icon_slot(window, true, &mut gdi, display), Ok(true));

    for y in icon.top..icon.top + 8 {
        let row: u8 = if y % 2 == 0 { 0x88 } else { 0x22 };
        for x in icon.right - 8..icon.right + 8 {
            let expected = if row & (0x80 >> (x & 7)) != 0 { ColorRef::WHITE } else { ColorRef::BLACK };
            assert_eq!(gdi.get_pixel(display, Point::new(x, y)), Ok(expected), "{x},{y}");
        }
    }
    assert_eq!(gdi.brush_origin(display), Ok(saved_origin));
}

#[test]
fn icon_drag_erases_the_slot_until_escape_or_capture_loss() {
    let mut user = User::new(180, 90);
    let class = user.register_class(b"Drag icon", Class { procedure: User::def_window_proc }).unwrap();
    let owner = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(10, 5, 65, 50),
        title: b"",
        visible: true,
    }).unwrap();
    user.close_window(owner).unwrap();
    user.set_window_procedure_on_display(owner, Some(User::def_window_proc_on_display)).unwrap();
    user.set_sys_colors(&[(COLOR_BACKGROUND, ColorRef::BLACK)]).unwrap();
    let icon = user.get_window_rect(owner).unwrap();
    let pixel = Point::new(icon.left, icon.top);
    let mut pixels = vec![0; 180 * 90];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(180, 90, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(owner, gdi, display, |_, _, _| unreachable!()).unwrap();
    };
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(display, pixel), Ok(ColorRef::WHITE));

    let mut start = Message::window(owner, WM_LBUTTONDOWN, MK_LBUTTON, 0);
    start.screen_point = Point::new(icon.left + 3, icon.top + 4);
    user.dispatch_message_on_display(start, &mut gdi, display).unwrap();
    assert_eq!(user.get_capture(), Some(owner));
    assert_eq!(gdi.get_pixel(display, pixel), Ok(ColorRef::BLACK));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(display, pixel), Ok(ColorRef::BLACK));
    assert_eq!(user.get_update_rect(owner), Ok(None));

    user.dispatch_message_on_display(Message::window(owner, WM_KEYDOWN, 0x1b, 0), &mut gdi, display).unwrap();
    assert_eq!(user.get_capture(), None);
    assert!(user.get_update_rect(owner).unwrap().is_some());
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(display, pixel), Ok(ColorRef::WHITE));

    user.dispatch_message(start).unwrap();
    assert_eq!(user.get_capture(), Some(owner));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(display, pixel), Ok(ColorRef::BLACK));
    assert_eq!(user.release_capture(), Some(owner));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(display, pixel), Ok(ColorRef::WHITE));
    assert_eq!(user.get_window_rect(owner), Ok(icon));
}

#[test]
fn icon_name_paints_the_source_title_or_the_fallback_in_its_own_window() {
    let mut user = User::new(100, 60);
    let class = user
        .register_class(b"Icon label", Class { procedure: User::def_window_proc })
        .unwrap();
    let source = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(50, 25, 100, 60),
            title: b"A",
            visible: true,
        })
        .unwrap();
    let label = user
        .create_popup_window(
            WindowSpec {
                class,
                parent: None,
                rect: Rect::new(12, 8, 42, 18),
                title: b"Label",
                visible: true,
            },
            None,
        )
        .unwrap();
    let mut pixels = vec![0; 100 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(100, 60, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(display, font).unwrap();
    assert_eq!(
        user.icon_name_window_proc(
            Message::window(label, WM_GETTEXTLENGTH, 0, 0),
            source,
            b"B",
            &mut gdi,
            display,
        ),
        Ok(5),
    );

    let paint = Message::window(label, WM_PAINT, 0, 0);
    for (title, expected) in [(b"A".as_slice(), b"A"), (b"", b"B")] {
        gdi.fill_solid_rect(display, Rect::new(0, 0, 100, 60), ColorRef::BLACK)
            .unwrap();
        user.set_window_text(source, title).unwrap();
        user.invalidate_rect(label, None, true).unwrap();
        assert_eq!(
            user.icon_name_window_proc(paint, source, b"B", &mut gdi, display),
            Ok(1),
        );
        assert_eq!(user.get_update_rect(label), Ok(None));

        // Draw the same label into an unoccupied rectangle for comparison.
        gdi.text_out(display, Point::new(53, 9), expected).unwrap();
        for y in 8..18 {
            for x in 12..42 {
                assert_eq!(
                    gdi.get_pixel(display, Point::new(x, y)),
                    gdi.get_pixel(display, Point::new(x + 38, y)),
                    "label pixel at ({x}, {y})",
                );
            }
        }
    }
}

#[test]
fn transient_icon_name_is_placed_and_painted_through_window_dispatch() {
    let mut user = User::new(160, 100);
    let class = user
        .register_class(b"Icon owner", Class { procedure: User::def_window_proc })
        .unwrap();
    let title = [b'A'; 62];
    let source = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 60, 40),
            title: &title,
            visible: true,
        })
        .unwrap();
    user.show_window_mode(source, ShowWindowMode::IconSlot(1)).unwrap();
    let active = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 60, 30),
            title: b"Active",
            visible: true,
        })
        .unwrap();
    user.set_active_window(Some(active)).unwrap();
    user.set_focus(Some(active)).unwrap();

    let mut pixels = vec![0; 160 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(160, 100, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(display, font).unwrap();
    let extent = gdi.text_extent(display, &title).unwrap();
    let width = (extent.x + 8).min(160);
    let label = user.show_icon_name(source, b"B", &gdi, display).unwrap();
    assert_eq!(user.get_class_name(label), Ok(&b"#32772"[..]));
    assert_eq!(user.get_class_word(label, GCW_STYLE), Ok(0x0003));
    assert_eq!(user.get_class_menu_name(label), Ok(None));
    assert_eq!(user.get_class_word(label, GCW_CBCLSEXTRA), Ok(0));
    assert_eq!(user.get_class_word(label, GCW_CBWNDEXTRA), Ok(0));
    assert_eq!(user.get_window_word(label, 0), Err(Error::InvalidParameter));
    assert_eq!(user.set_window_long(label, 0, 7), Err(Error::InvalidParameter));
    let bounds = user.get_window_rect(label).unwrap();
    assert_eq!(bounds, Rect::new(160 - width, 72 - extent.y - 4, 160, 71));
    assert_eq!(user.get_focus(), Some(active));
    assert_eq!(user.get_active_window(), Some(active));
    let message = user.peek_message(MessageFilter {
        window: Some(label),
        range: Some((WM_PAINT, WM_PAINT)),
    }, true).unwrap();
    assert_eq!(user.dispatch_message(message), Ok(0));
    assert!(user.get_update_rect(label).unwrap().is_some());
    assert_eq!(user.dispatch_message_on_display(message, &mut gdi, display), Ok(1));
    assert_eq!(user.get_update_rect(label), Ok(None));
    assert!((bounds.left..bounds.right).any(|x| (bounds.top..bounds.bottom).any(|y| {
        gdi.get_pixel(display, Point::new(x, y)) == Ok(ColorRef::WHITE)
    })));

    let default = user.set_class_procedure(label, |user, message| {
        if message.id == WM_PAINT { 17 } else { user.def_window_proc(message) }
    }).unwrap();
    let replacement = user.show_icon_name(source, b"B", &gdi, display).unwrap();
    assert!(!user.is_window(label));
    let paint = Message::window(replacement, WM_PAINT, 0, 0);
    assert_eq!(user.dispatch_message_on_display(paint, &mut gdi, display), Ok(17));
    assert!(user.get_update_rect(replacement).unwrap().is_some());
    user.set_class_procedure(replacement, default).unwrap();
    user.open_icon(source).unwrap();
    assert!(!user.is_window(replacement));
    user.show_window_mode(source, ShowWindowMode::IconSlot(1)).unwrap();
    let label = user.show_icon_name(source, b"B", &gdi, display).unwrap();
    user.destroy_window(source).unwrap();
    assert!(!user.is_window(label));
    user.hide_icon_name().unwrap();
}

#[test]
fn shifted_pointer_tracks_icon_names_and_uses_the_module_string_for_empty_titles() {
    let mut user = User::new(240, 100);
    let class = user
        .register_class(b"Icon owner", Class { procedure: User::def_window_proc })
        .unwrap();
    let module = resources::Resources::parse(include_bytes!("fixtures/string-table.ne")).unwrap();
    user.load_icon_name_resources(&module).unwrap();
    let mut icons = [WindowHandle::DESKTOP; 2];
    for (slot, (icon, title)) in icons.iter_mut().zip([b"".as_slice(), b"AB"]).enumerate() {
        *icon = user.create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 60, 30),
            title,
            visible: true,
        }).unwrap();
        user.show_window_mode(*icon, ShowWindowMode::IconSlot(slot as u8)).unwrap();
    }
    let [first, second] = icons;
    let mut pixels = vec![0; 240 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(240, 100, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(display, font).unwrap();

    let move_to = |user: &mut User, gdi: &mut Gdi<'_>, point| {
        user.post_mouse(WM_MOUSEMOVE, point, 0).unwrap();
        let message = user.peek_message(MessageFilter {
            window: None,
            range: Some((WM_NCMOUSEMOVE, WM_MOUSEMOVE)),
        }, true).unwrap();
        assert!(matches!(message.id, WM_MOUSEMOVE | WM_NCMOUSEMOVE));
        user.dispatch_message_on_display(message, gdi, display).unwrap();
    };
    let name_window = |user: &User, owner| {
        user.children(WindowHandle::DESKTOP)
            .find(|&child| user.get_window_owner(child) == Ok(Some(owner)))
    };
    move_to(&mut user, &mut gdi, Point::new(20, 85));
    assert_eq!(name_window(&user, first), None);
    user.post_key(VK_SHIFT, true).unwrap();
    move_to(&mut user, &mut gdi, Point::new(20, 85));
    let label = name_window(&user, first).unwrap();
    assert_eq!(user.get_window_text(label), Ok(b"Workspace".as_slice()));
    let extent = gdi.text_extent(display, b"Workspace").unwrap();
    let bounds = user.get_window_rect(label).unwrap();
    assert_eq!(bounds.right - bounds.left, extent.x + 8);
    move_to(&mut user, &mut gdi, Point::new(21, 86));
    assert_eq!(name_window(&user, first), Some(label));
    move_to(&mut user, &mut gdi, Point::new(100, 85));
    assert!(!user.is_window(label));
    let label = name_window(&user, second).unwrap();
    let bounds = user.get_window_rect(label).unwrap();
    move_to(&mut user, &mut gdi, Point::new(bounds.left, bounds.top));
    assert!(!user.is_window(label));
    move_to(&mut user, &mut gdi, Point::new(100, 85));
    let label = name_window(&user, second).unwrap();
    user.post_key(VK_SHIFT, false).unwrap();
    assert!(!user.is_window(label));
}

#[test]
fn iconic_window_keeps_its_tree_and_restores_geometry_through_mouse_input() {
    let mut user = User::new(180, 110);
    let class = user
        .register_class(
            b"Icon",
            Class {
                procedure: |user, msg| {
                    if msg.id == WM_MOVE {
                        let handle = msg.window.unwrap();
                        if user.get_parent(handle).unwrap().is_some() && user.get_window_owner(handle).unwrap().is_none() {
                            assert_eq!(user.client_to_screen(handle, Point::default()), Ok(msg.client_point));
                            user.set_window_data(handle, msg.client_point.y as u32).unwrap();
                        }
                    }
                    if msg.id == WM_SIZE {
                        let width = msg.client_point.x as u32;
                        user.set_window_data(msg.window.unwrap(), (msg.wparam << 16) | width)
                            .unwrap();
                    }
                    user.def_window_proc(msg)
                },
            },
        )
        .unwrap();
    let original = Rect::new(20, 10, 105, 72);
    let owner = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: original,
            title: b"Owner",
            visible: true,
        })
        .unwrap();
    let child = user
        .create_window(WindowSpec {
            class,
            parent: Some(owner),
            rect: Rect::new(1, 1, 30, 30),
            title: b"Child",
            visible: true,
        })
        .unwrap();
    let popup = user
        .create_popup_window(
            WindowSpec {
                class,
                parent: None,
                rect: Rect::new(120, 10, 150, 40),
                title: b"Popup",
                visible: true,
            },
            Some(owner),
        )
        .unwrap();
    user.set_focus(Some(child)).unwrap();
    user.set_capture(child).unwrap();
    user.set_active_window(Some(owner)).unwrap();
    assert_eq!(user.close_window(child), Ok(false));
    assert_eq!(user.open_icon(popup), Ok(false));
    assert!(user.is_window_visible(owner));
    assert_eq!(user.close_window(owner), Ok(true));
    assert_eq!(user.close_window(owner), Ok(false));
    assert!(user.is_iconic(owner));
    assert!(!user.is_window_visible(owner));
    assert!(user.is_window(child));
    assert!(!user.is_window_visible(child));
    assert!(!user.is_window_visible(popup));
    assert!(!user.any_popup());
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_active_window(), None);

    let icon = user.get_window_rect(owner).unwrap();
    assert_eq!(icon, Rect::new(0, 82, 80, 110));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(1, 83, 30, 112)));
    assert_eq!(user.window_data(child), Ok(83));
    assert_eq!(user.window_data(owner), Ok((SIZEICONIC << 16) | 80));
    let cover = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: icon,
            title: b"Cover",
            visible: true,
        })
        .unwrap();
    user.bring_window_to_top(cover).unwrap();
    let mut seen = Vec::new();
    assert!(user.enum_windows(0, |_, window, _| {
        seen.push(window);
        true
    }));
    assert_eq!(seen, [cover, owner, popup]);
    assert_eq!(
        user.window_from_point(Point::new(icon.left, icon.top)),
        Some(owner)
    );
    assert_eq!(
        user.peek_message(MessageFilter {
            window: Some(owner),
            range: Some((WM_PAINT, WM_PAINT)),
        }, false).unwrap().window,
        Some(owner)
    );
    let mut pixels = vec![0; 180 * 110];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(180, 110, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.paint(owner, &mut gdi, display, |_, _, _| {
        panic!("icon uses its own renderer")
    })
    .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(icon.left, icon.top)),
        Ok(ColorRef::WHITE)
    );
    user.post_mouse(WM_LBUTTONDBLCLK, Point::new(icon.left, icon.top), 0)
        .unwrap();
    let msg = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(msg.window, Some(owner));
    user.dispatch_message(msg).unwrap();
    assert!(!user.is_iconic(owner));
    assert!(user.is_window_visible(owner));
    assert_eq!(user.get_window_rect(owner), Ok(original));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(21, 11, 50, 40)));
    assert_eq!(user.window_data(child), Ok(11));
    assert_eq!(
        user.window_data(owner),
        Ok(original.right.abs_diff(original.left))
    );
    assert_eq!(user.get_active_window(), Some(owner));
    assert!(user.is_window_visible(child));
    assert!(user.is_window_visible(popup));
    assert!(user.any_popup());
}

#[test]
fn interactive_icon_open_honors_query_before_restoring_or_zooming() {
    const QUERIES: PropertyKey<'static> = PropertyKey::Name(b"query-open-count");
    let mut user = User::new(180, 110);
    let class = user.register_class(b"QueryOpen", Class {
        procedure: |user, message| {
            if message.id == WM_QUERYOPEN {
                let window = message.window.unwrap();
                assert!(user.is_iconic(window));
                assert_eq!((message.wparam, message.lparam), (0, 0));
                let count = user.get_prop(window, QUERIES).unwrap().unwrap_or(0);
                user.set_prop(window, QUERIES, count + 1).unwrap();
                match user.window_data(window).unwrap() {
                    0 => return 0,
                    2 => {
                        user.def_window_proc(Message::window(window, WM_SYSCOMMAND, SC_ICON, 0));
                        assert!(user.is_iconic(window));
                        user.destroy_window(window).unwrap();
                        return 1;
                    }
                    _ => {}
                }
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let bounds = Rect::new(20, 10, 105, 72);
    let window = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: bounds,
        title: b"Window",
        visible: true,
    }).unwrap();
    assert_eq!(user.close_window(window), Ok(true));
    let icon = user.get_window_rect(window).unwrap();
    let mut pixels = vec![0; 180 * 110];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(180, 110, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let open = Message::window(window, WM_LBUTTONDBLCLK, 0, 0);
    let mut shifted = open;
    shifted.modifiers.shift = true;
    let toggle = Message::window(window, WM_SYSCOMMAND, SC_ICON, 0);
    let zoom = Message::window(window, WM_SYSCOMMAND, SC_ZOOM, 0);
    let alt_enter = Message::window(window, WM_SYSKEYDOWN, 0x0d, 1 << 29);
    user.dispatch_message(Message { lparam: 0, ..alt_enter }).unwrap();
    assert_eq!(user.get_prop(window, QUERIES), Ok(None));
    for (index, message) in [open, shifted, toggle, zoom, alt_enter].into_iter().enumerate() {
        user.dispatch_message_on_display(message, &mut gdi, display).unwrap();
        assert!(user.is_iconic(window));
        assert_eq!(user.get_window_rect(window), Ok(icon));
        assert_eq!(user.get_active_window(), None);
        assert_eq!(user.get_prop(window, QUERIES), Ok(Some(index as u32 + 1)));
    }

    user.set_window_data(window, 1).unwrap();
    user.dispatch_message_on_display(alt_enter, &mut gdi, display).unwrap();
    assert_eq!(user.get_prop(window, QUERIES), Ok(Some(6)));
    assert_eq!(user.get_window_rect(window), Ok(bounds));
    assert!(!user.is_iconic(window));
    user.dispatch_message_on_display(alt_enter, &mut gdi, display).unwrap();
    assert!(!user.is_iconic(window));
    assert_eq!(user.close_window(window), Ok(true));

    user.set_window_data(window, 1).unwrap();
    user.post_key(VK_SHIFT, true).unwrap();
    let point = Point::new(icon.left + 1, icon.top + 1);
    user.post_mouse(WM_LBUTTONDBLCLK, point, MK_LBUTTON).unwrap();
    let mouse = MessageFilter {
        window: Some(window),
        range: Some((WM_LBUTTONDBLCLK, WM_LBUTTONDBLCLK)),
    };
    let click = user.peek_message(mouse, true).unwrap();
    assert!(click.modifiers.shift);
    user.post_key(VK_SHIFT, false).unwrap();
    user.dispatch_message_on_display(click, &mut gdi, display).unwrap();
    assert!(user.is_fullscreen(window));
    assert_eq!(user.get_active_window(), Some(window));
    assert_eq!(user.get_prop(window, QUERIES), Ok(Some(7)));
    assert_eq!(user.close_window(window), Ok(true));

    user.set_window_data(window, 2).unwrap();
    user.dispatch_message(toggle).unwrap();
    assert!(!user.is_window(window));
}

#[test]
fn popup_visibility_messages_observe_oem_order() {
    let mut user = User::new(180, 110);
    let class = user.register_class(b"PopupVisibility", Class {
        procedure: |user, message| {
            let window = message.window.unwrap();
            let event = match message.id {
                WM_SHOWWINDOW => {
                    assert_eq!((message.wparam, message.lparam), (0, 0));
                    assert!(user.is_window_visible(window));
                    assert_eq!(user.show_window(window, false), Ok(true));
                    let history = user.window_data(window).unwrap();
                    if history == 1231 {
                        user.destroy_window(window).unwrap();
                        return 0;
                    }
                    2
                }
                WM_SETVISIBLE => {
                    assert_eq!(message.lparam, 0);
                    assert_eq!(user.is_window_visible(window), message.wparam == 1);
                    if message.wparam == 1 { 1 } else { 3 }
                }
                _ => return user.def_window_proc(message),
            };
            let history = user.window_data(window).unwrap();
            user.set_window_data(window, history * 10 + event).unwrap();
            0
        },
    }).unwrap();
    let popup = user.create_popup_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(20, 10, 105, 72),
        title: b"Popup",
        visible: false,
    }, None).unwrap();
    assert_eq!(user.show_window(popup, false), Ok(false));
    assert_eq!(user.window_data(popup), Ok(0));
    assert_eq!(user.show_window(popup, true), Ok(false));
    assert_eq!(user.show_window(popup, true), Ok(true));
    assert_eq!(user.window_data(popup), Ok(1));
    assert_eq!(user.show_window(popup, false), Ok(true));
    assert_eq!(user.show_window(popup, false), Ok(false));
    assert_eq!(user.window_data(popup), Ok(123));
    assert_eq!(user.show_window(popup, true), Ok(false));
    assert_eq!(user.show_window(popup, false), Ok(true));
    assert!(!user.is_window(popup));
}

#[test]
fn owner_icon_transitions_delegate_popup_visibility_to_its_procedure() {
    let mut user = User::new(240, 120);
    let class = user.register_class(b"OwnedPopup", Class {
        procedure: |user, message| {
            if message.id == WM_SHOWWINDOW && message.lparam != 0 {
                let popup = message.window.unwrap();
                let owner = user.get_window_owner(popup).unwrap().unwrap();
                match message.lparam {
                    SW_PARENTCLOSING => {
                        assert_eq!(message.wparam, 0);
                        assert!(user.is_iconic(owner));
                        assert!(user.is_window_visible(popup));
                    }
                    SW_PARENTOPENING => {
                        assert_eq!(message.wparam, 1);
                        assert!(!user.is_iconic(owner));
                        assert!(!user.is_window_visible(popup));
                    }
                    _ => panic!("unexpected reason"),
                }
                let history = user.window_data(popup).unwrap();
                user.set_window_data(popup, history * 10 + message.lparam as u32).unwrap();
                if user.get_window_text(popup) == Ok(&b"Keep visible"[..]) {
                    return 0;
                }
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let spec = WindowSpec {
        class,
        parent: None,
        rect: Rect::new(20, 10, 105, 72),
        title: b"Owner",
        visible: true,
    };
    let owner = user.create_window(spec).unwrap();
    let popup = user.create_popup_window(WindowSpec { title: b"Default", ..spec }, Some(owner)).unwrap();
    let veto = user.create_popup_window(WindowSpec { title: b"Keep visible", ..spec }, Some(owner)).unwrap();
    let hidden = user.create_popup_window(WindowSpec { visible: false, ..spec }, Some(owner)).unwrap();
    let independent = user.create_popup_window(spec, None).unwrap();

    assert_eq!(user.close_window(owner), Ok(true));
    assert!(!user.is_window_visible(popup));
    assert!(user.is_window_visible(veto));
    assert!(!user.is_window_visible(hidden));
    assert!(user.is_window_visible(independent));
    assert_eq!(user.window_data(popup), Ok(1));
    assert_eq!(user.window_data(veto), Ok(1));
    assert_eq!(user.window_data(hidden), Ok(0));
    assert_eq!(user.window_data(independent), Ok(0));

    assert_eq!(user.open_icon(owner), Ok(true));
    assert!(user.is_window_visible(popup));
    assert!(user.is_window_visible(hidden));
    assert_eq!(user.window_data(popup), Ok(13));
    assert_eq!(user.window_data(veto), Ok(1));
    assert_eq!(user.window_data(hidden), Ok(3));
    assert_eq!(user.window_data(independent), Ok(0));
}

#[test]
fn system_icon_command_toggles_and_system_close_hides_popups() {
    let mut user = User::new(180, 110);
    let class = user
        .register_class(
            b"Icon",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let spec = WindowSpec {
        class,
        parent: None,
        rect: Rect::new(10, 10, 100, 60),
        title: b"",
        visible: true,
    };
    let tiled = user.create_window(spec).unwrap();
    let popup = user.create_popup_window(spec, Some(tiled)).unwrap();
    user.send_message(popup, WM_SYSCOMMAND, SC_CLOSE, 0)
        .unwrap();
    assert!(user.is_window(popup));
    assert!(!user.is_window_visible(popup));
    user.send_message(tiled, WM_SYSCOMMAND, SC_CLOSE, 0)
        .unwrap();
    assert!(user.is_iconic(tiled));
    user.send_message(tiled, WM_SYSCOMMAND, SC_ICON, 0).unwrap();
    assert!(!user.is_iconic(tiled));
    user.send_message(tiled, WM_SYSCOMMAND, SC_ICON, 0).unwrap();
    assert!(user.is_iconic(tiled));
    user.send_message(tiled, WM_CLOSE, 0, 0).unwrap();
    assert!(!user.is_window(tiled));
    assert!(!user.is_window(popup));
}

#[test]
fn show_window_modes_support_nonactivating_open_and_explicit_icon_slots() {
    let mut user = User::new(180, 110);
    let class = user
        .register_class(
            b"Display",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let normal = Rect::new(10, 10, 100, 60);
    let spec = WindowSpec {
        class,
        parent: None,
        rect: normal,
        title: b"",
        visible: true,
    };
    let active = user.create_window(spec).unwrap();
    let hidden = user
        .create_window(WindowSpec {
            visible: false,
            ..spec
        })
        .unwrap();
    let popup = user
        .create_popup_window(
            WindowSpec {
                visible: false,
                ..spec
            },
            Some(active),
        )
        .unwrap();
    user.set_active_window(Some(active)).unwrap();
    assert_eq!(
        user.show_window_mode(popup, ShowWindowMode::OpenWithoutActivation),
        Ok(false)
    );
    assert!(user.is_window_visible(popup));
    assert_eq!(user.get_active_window(), Some(active));
    assert_eq!(user.show_window_mode(popup, ShowWindowMode::Hide), Ok(true));
    assert!(!user.is_window_visible(popup));
    assert_eq!(
        user.show_window_mode(active, ShowWindowMode::Hide),
        Ok(true)
    );
    assert!(user.is_window_visible(active));

    assert_eq!(
        user.show_window_mode(hidden, ShowWindowMode::IconSlot(1)),
        Ok(false)
    );
    assert_eq!(
        user.get_window_rect(hidden),
        Ok(Rect::new(80, 82, 160, 110))
    );
    // Signed results from OEM USER 09:04C3 for one and two rows of icons.
    let points = [(0, 81), (79, 109), (80, 82), (160, 82), (-1, 82), (1, 54), (1, 110)];
    let slots = |user: &User| points.map(|(x, y)| user.icon_slot_at_point(Point::new(x, y)));
    assert_eq!(slots(&user), [None, Some(0), Some(1), Some(2), Some(0), None, Some(-2)]);
    user.show_window_mode(hidden, ShowWindowMode::IconSlot(2)).unwrap();
    assert_eq!(slots(&user), [Some(2), Some(0), Some(1), Some(2), Some(0), Some(2), Some(-2)]);
    user.show_window_mode(hidden, ShowWindowMode::IconSlot(1)).unwrap();
    assert_eq!(user.icon_window_at_slot(1), Some(hidden));
    assert_eq!(user.icon_window_at_slot(0), None);
    assert_eq!(user.icon_window_at_slot(257), None);
    assert!(user.is_iconic(hidden));
    assert_eq!(
        user.show_window_mode(active, ShowWindowMode::IconSlot(1)),
        Err(Error::Capacity)
    );
    assert_eq!(
        user.show_window_mode(active, ShowWindowMode::IconSlot(128)),
        Err(Error::InvalidParameter)
    );
    assert!(!user.is_iconic(active));
    user.show_window(hidden, false).unwrap();
    assert_eq!(
        user.show_window_mode(hidden, ShowWindowMode::Icon),
        Ok(false)
    );
    assert!(!user.is_window_visible(hidden));
    assert_eq!(user.window_from_point(Point::new(80, 82)), Some(hidden));
    assert_eq!(
        user.show_window_mode(hidden, ShowWindowMode::OpenWithoutActivation),
        Ok(true)
    );
    assert_eq!(user.icon_window_at_slot(1), None);
    assert_eq!(user.icon_slot_at_point(Point::new(80, 82)), Some(1));
    assert!(!user.is_iconic(hidden));
    assert_eq!(user.get_window_rect(hidden), Ok(normal));
    assert_eq!(user.get_active_window(), Some(active));
    assert_eq!(
        user.show_window_mode(hidden, ShowWindowMode::Open),
        Ok(true)
    );
    assert_eq!(user.get_active_window(), Some(hidden));
    user.close_window(hidden).unwrap();
    assert_eq!(user.icon_window_at_slot(1), Some(hidden));
    user.open_icon(hidden).unwrap();
    user.show_window_mode(active, ShowWindowMode::IconSlot(1)).unwrap();
    user.close_window(hidden).unwrap();
    assert_eq!(user.icon_window_at_slot(1), Some(active));
    assert_eq!(user.icon_window_at_slot(0), Some(hidden));
}

#[test]
fn swap_replaces_visible_tiled_window_in_place_and_moves_its_tree_to_an_icon() {
    let mut user = User::new(180, 110);
    let class = user
        .register_class(
            b"Swap",
            Class {
                procedure: |user, msg| {
                    if msg.id == WM_MOVE {
                        let handle = msg.window.unwrap();
                        if user.get_parent(handle).unwrap().is_some() {
                            assert_eq!(user.client_to_screen(handle, Point::default()), Ok(msg.client_point));
                            user.set_window_data(handle, msg.client_point.y as u32).unwrap();
                        }
                    }
                    if msg.id == WM_SIZE {
                        user.set_window_data(msg.window.unwrap(), 1 + msg.wparam)
                            .unwrap();
                    }
                    user.def_window_proc(msg)
                },
            },
        )
        .unwrap();
    let bounds = Rect::new(20, 10, 100, 76);
    let spec = WindowSpec {
        class,
        parent: None,
        rect: bounds,
        title: b"",
        visible: true,
    };
    let old = user.create_window(spec).unwrap();
    let child = user
        .create_window(WindowSpec {
            parent: Some(old),
            rect: Rect::new(0, 0, 20, 20),
            ..spec
        })
        .unwrap();
    let new = user
        .create_window(WindowSpec {
            rect: Rect::new(5, 5, 25, 25),
            visible: false,
            ..spec
        })
        .unwrap();
    let overlay = user
        .create_window(WindowSpec {
            rect: Rect::new(50, 30, 90, 72),
            ..spec
        })
        .unwrap();
    assert_eq!(
        user.show_window_mode(new, ShowWindowMode::Swap(child)),
        Err(Error::Unsupported)
    );
    assert_eq!(
        user.show_window_mode(new, ShowWindowMode::Swap(new)),
        Ok(false)
    );
    assert_eq!(
        user.show_window_mode(overlay, ShowWindowMode::Swap(old)),
        Ok(true)
    );
    assert!(!user.is_iconic(old));

    user.set_focus(Some(child)).unwrap();
    user.set_capture(child).unwrap();
    assert_eq!(
        user.show_window_mode(new, ShowWindowMode::Swap(old)),
        Ok(false)
    );
    assert_eq!(user.get_window_rect(new), Ok(bounds));
    assert!(user.is_window_visible(new));
    assert_eq!(user.window_from_point(Point::new(21, 11)), Some(new));
    assert_eq!(user.window_from_point(Point::new(55, 35)), Some(overlay));
    assert!(user.is_iconic(old));
    assert_eq!(user.window_data(old), Ok(1 + SIZEICONIC));
    assert_eq!(user.window_data(new), Ok(1 + SIZENORMAL));
    assert!(!user.is_window_visible(child));
    assert_eq!(user.window_data(child), Ok(82));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_active_window(), Some(new));
    assert!(user.open_icon(old).unwrap());
    assert_eq!(user.get_window_rect(old), Ok(bounds));
    assert!(user.is_window_visible(child));
    assert_eq!(user.window_data(child), Ok(10));
}

#[test]
fn fullscreen_copies_clean_client_pixels_and_repaints_revealed_peers() {
    use dcpu32_gdi::{ColorRef, Gdi};

    let mut user = User::new(192, 96);
    let class = user.register_class(b"Zoom", Class { procedure: User::def_window_proc }).unwrap();
    let spec = WindowSpec {
        class,
        parent: None,
        rect: Rect::new(40, 25, 100, 65),
        title: b"",
        visible: true,
    };
    let peer = user.create_window(WindowSpec { rect: Rect::new(0, 0, 30, 20), ..spec }).unwrap();
    let window = user.create_window(spec).unwrap();
    let mark = Point::new(6, 7);
    let covered = Point::new(9, 7);
    let damaged = Point::new(12, 7);
    let clean_source = user.client_to_screen(window, mark).unwrap();
    let covered_source = user.client_to_screen(window, covered).unwrap();
    let damaged_source = user.client_to_screen(window, damaged).unwrap();
    let popup = user.create_popup_window(WindowSpec {
        rect: Rect::new(covered_source.x, covered_source.y, covered_source.x + 1, covered_source.y + 1),
        ..spec
    }, Some(peer)).unwrap();
    assert_eq!(user.window_from_point(covered_source), Some(popup));

    let mut pixels = [0; 192 * 96];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(192, 96, &mut pixels).unwrap();
    let display = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(display, bitmap).unwrap();
    let red = ColorRef::rgb(190, 0, 0);
    let blue = ColorRef::rgb(0, 0, 190);
    for (point, color) in [(clean_source, red), (covered_source, blue), (damaged_source, blue)] {
        gdi.set_pixel(display, point, color).unwrap();
    }
    for point in [mark, covered] {
        user.validate_rect(window, Some(Rect::new(point.x, point.y, point.x + 1, point.y + 1))).unwrap();
    }
    user.validate_rect(peer, None).unwrap();
    assert_eq!(user.show_window_mode_on_display(window, ShowWindowMode::Fullscreen, &mut gdi, display), Ok(true));
    assert!(user.is_window_visible(peer));
    assert_eq!(user.set_focus(Some(peer)), Err(Error::InvalidWindow));
    assert_eq!(user.set_capture(peer), Err(Error::InvalidWindow));
    assert_eq!(user.window_from_point(covered_source), Some(window));
    assert!(user.peek_message(MessageFilter {
        window: Some(peer),
        range: Some((WM_PAINT, WM_PAINT)),
    }, false).is_none());
    assert_eq!(user.client_to_screen(window, mark), Ok(mark));
    assert_eq!(gdi.get_pixel(display, mark), Ok(red));
    assert_eq!(gdi.get_pixel(display, covered), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(display, damaged), Ok(ColorRef::BLACK));
    gdi.set_pixel(display, clean_source, ColorRef::BLACK).unwrap();

    let exposed = Point::new(140, 40);
    let reserved = Point::new(140, 85);
    for point in [exposed, reserved] {
        gdi.set_pixel(display, point, ColorRef::WHITE).unwrap();
    }
    user.toggle_fullscreen_on_display(window, &mut gdi, display).unwrap();
    assert_eq!(gdi.get_pixel(display, exposed), Ok(user.get_sys_color(COLOR_BACKGROUND)));
    assert_eq!(gdi.get_pixel(display, reserved), Ok(ColorRef::WHITE));
    assert_eq!(user.get_window_rect(window), Ok(spec.rect));
    assert_eq!(gdi.get_pixel(display, clean_source), Ok(red));
    assert!(user.is_window_visible(peer));
    assert_eq!(user.get_update_rect(peer), Ok(Some(Rect::new(0, 0, 30, 20))));
}

#[test]
fn fullscreen_transitions_report_the_client_move_before_size() {
    let mut user = User::new(180, 110);
    let class = user.register_class(b"Restore", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        match (message.id, user.window_data(window).unwrap()) {
            (WM_MOVE, 10) => {
                assert!(user.is_fullscreen(window));
                assert_eq!(message.client_point, Point::new(0, 0));
                user.set_window_data(window, 11).unwrap();
            }
            (WM_SIZE, 11) if message.wparam == SIZEFULLSCREEN => {
                assert_eq!(message.client_point, Point::new(180, 110));
                user.set_window_data(window, 12).unwrap();
            }
            (WM_MOVE, 1) => {
                assert_eq!(message.client_point, Point::new(25, 12));
                assert_eq!(user.client_to_screen(window, Point::new(0, 0)), Ok(message.client_point));
                user.set_window_data(window, 2).unwrap();
            }
            (WM_SIZE, 2) if message.wparam == SIZENORMAL => {
                assert_eq!(message.client_point, Point::new(65, 68));
                user.set_window_data(window, 3).unwrap();
            }
            _ => {}
        }
        user.def_window_proc(message)
    }}).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(25, 12, 90, 80), title: b"", visible: true,
    }).unwrap();
    let child_class = user.register_class(b"Restore child", Class { procedure: |user, message| {
        if message.id == WM_MOVE {
            let window = message.window.unwrap();
            let point = message.client_point;
            assert_eq!(user.client_to_screen(window, Point::default()), Ok(point));
            user.set_window_data(window, ((point.x as u32) << 16) | point.y as u32).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let child = user.create_window(WindowSpec {
        class: child_class, parent: Some(window), rect: Rect::new(4, 5, 40, 35), title: b"", visible: true,
    }).unwrap();
    let grandchild = user.create_window(WindowSpec {
        class: child_class, parent: Some(child), rect: Rect::new(2, 3, 10, 11), title: b"", visible: true,
    }).unwrap();
    user.set_window_data(window, 10).unwrap();
    user.show_window_mode(window, ShowWindowMode::Fullscreen).unwrap();
    assert_eq!(user.window_data(window), Ok(12));
    assert_eq!(user.window_data(child), Ok((4 << 16) | 5));
    assert_eq!(user.window_data(grandchild), Ok((6 << 16) | 8));
    user.set_window_data(window, 1).unwrap();
    user.send_message(window, WM_SYSCOMMAND, SC_ZOOM, 0).unwrap();
    assert_eq!(user.window_data(window), Ok(3));
    assert_eq!(user.window_data(child), Ok((29 << 16) | 17));
    assert_eq!(user.window_data(grandchild), Ok((31 << 16) | 20));
}

#[test]
fn fullscreen_covers_the_desktop_and_restores_tiled_peers_and_saved_bounds() {
    let mut user = User::new(180, 110);
    let class = user
        .register_class(
            b"Zoom",
            Class {
                procedure: |user, msg| {
                    if msg.id == WM_SIZE {
                        user.set_window_data(msg.window.unwrap(), msg.wparam)
                            .unwrap();
                    }
                    user.def_window_proc(msg)
                },
            },
        )
        .unwrap();
    let normal = Rect::new(10, 10, 80, 75);
    let spec = WindowSpec {
        class,
        parent: None,
        rect: normal,
        title: b"",
        visible: true,
    };
    let first = user.create_window(spec).unwrap();
    let second = user.create_window(spec).unwrap();
    let child = user
        .create_window(WindowSpec {
            parent: Some(first),
            rect: Rect::new(5, 4, 20, 24),
            ..spec
        })
        .unwrap();
    user.set_focus(Some(second)).unwrap();
    assert_eq!(
        user.show_window_mode(child, ShowWindowMode::Fullscreen),
        Err(Error::Unsupported)
    );
    assert_eq!(
        user.show_window_mode(first, ShowWindowMode::Fullscreen),
        Ok(true)
    );
    assert!(user.is_fullscreen(first));
    assert_eq!(user.get_window_rect(first), Ok(Rect::new(0, 0, 180, 110)));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(5, 4, 20, 24)));
    assert_eq!(user.window_data(first), Ok(SIZEFULLSCREEN));
    assert!(user.is_window_visible(child));
    assert!(user.is_window_visible(second));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_active_window(), Some(first));
    assert_eq!(user.window_from_point(Point::new(179, 109)), Some(first));

    let moved = Rect::new(25, 12, 90, 80);
    user.move_window(first, moved).unwrap();
    assert_eq!(user.get_window_rect(first), Ok(Rect::new(0, 0, 180, 110)));
    user.send_message(first, WM_SYSCOMMAND, SC_ZOOM, 0).unwrap();
    assert!(!user.is_fullscreen(first));
    assert_eq!(user.get_window_rect(first), Ok(moved));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(30, 16, 45, 36)));
    assert_eq!(user.window_data(first), Ok(SIZENORMAL));
    assert!(user.is_window_visible(second));

    user.show_window_mode(first, ShowWindowMode::Fullscreen)
        .unwrap();
    assert_eq!(
        user.show_window_mode(second, ShowWindowMode::Fullscreen),
        Ok(true)
    );
    assert!(!user.is_fullscreen(first));
    assert!(user.is_fullscreen(second));
    assert_eq!(user.get_window_rect(first), Ok(moved));
    let hidden = user
        .create_window(WindowSpec {
            rect: moved,
            visible: false,
            ..spec
        })
        .unwrap();
    assert_eq!(
        user.show_window_mode(hidden, ShowWindowMode::Swap(second)),
        Ok(false)
    );
    assert!(!user.is_fullscreen(second));
    assert!(user.is_iconic(second));
    assert!(user.is_fullscreen(hidden));
    assert_eq!(user.get_window_rect(hidden), Ok(Rect::new(0, 0, 180, 110)));
    assert_eq!(user.window_data(hidden), Ok(SIZEFULLSCREEN));
    assert!(user.is_window_visible(first));
    assert_eq!(user.window_from_point(Point::new(179, 109)), Some(hidden));
    user.send_message(hidden, WM_SYSCOMMAND, SC_ZOOM, 0)
        .unwrap();
    assert_eq!(user.get_window_rect(hidden), Ok(normal));
    assert!(user.is_window_visible(first));
    user.show_window_mode(hidden, ShowWindowMode::Fullscreen)
        .unwrap();
    user.destroy_window(hidden).unwrap();
    assert!(user.is_window_visible(first));
}

#[test]
fn display_modes_publish_the_client_calculation_with_the_new_bounds() {
    let mut user = User::new(180, 110);
    let class = user.register_class(b"Display client", Class {
        procedure: |user, message| {
            let window = message.window.unwrap();
            if message.id == WM_NCCALCSIZE {
                let mut client = user.non_client_calc_rect(window).unwrap();
                if client.right - client.left >= 20 {
                    let inset = if user.window_data(window).unwrap() == 1 { 30 }
                        else if client.right - client.left == 180 { 4 } else { 2 };
                    client.left += inset;
                    user.set_non_client_calc_rect(window, client).unwrap();
                }
                return 0;
            }
            if message.id == WM_SIZE {
                let rect = user.get_client_rect(window).unwrap();
                assert_eq!(message.client_point, Point::new(rect.right, rect.bottom));
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let normal = Rect::new(10, 10, 90, 75);
    let screen = Rect::new(0, 0, 180, 110);
    let spec = WindowSpec { class, parent: None, rect: normal, title: b"", visible: true };
    let first = user.create_window(spec).unwrap();
    let replacement = user.create_window(WindowSpec { visible: false, ..spec }).unwrap();
    let child_class = user.register_class(b"Child", Class { procedure: User::def_window_proc }).unwrap();
    for parent in [first, replacement] {
        user.create_window(WindowSpec {
            class: child_class,
            parent: Some(parent),
            rect: Rect::new(i32::MAX - 24, 0, i32::MAX - 20, 1),
            ..spec
        }).unwrap();
    }

    user.set_window_data(first, 1).unwrap();
    assert_eq!(
        user.show_window_mode(first, ShowWindowMode::Fullscreen),
        Err(Error::InvalidParameter)
    );
    assert!(!user.is_fullscreen(first));
    assert_eq!(user.get_window_rect(first), Ok(normal));
    assert_eq!(user.get_client_rect(first), Ok(Rect::new(0, 0, 78, 65)));

    user.set_window_data(first, 0).unwrap();
    user.show_window_mode(first, ShowWindowMode::Fullscreen).unwrap();
    assert_eq!(user.get_client_rect(first), Ok(Rect::new(0, 0, 176, 110)));
    user.set_window_data(first, 1).unwrap();
    assert_eq!(
        user.show_window_mode(first, ShowWindowMode::Open),
        Err(Error::InvalidParameter)
    );
    assert!(user.is_fullscreen(first));
    assert_eq!(user.get_window_rect(first), Ok(screen));

    user.set_window_data(replacement, 1).unwrap();
    let swap = ShowWindowMode::Swap(first);
    assert_eq!(user.show_window_mode(replacement, swap), Err(Error::InvalidParameter));
    assert!(user.is_fullscreen(first));
    assert!(!user.is_iconic(first));
    assert!(!user.is_window_visible(replacement));
    user.set_window_data(replacement, 0).unwrap();
    assert_eq!(user.show_window_mode(replacement, swap), Ok(false));
    assert!(user.is_fullscreen(replacement));
    assert!(user.is_iconic(first));
    assert_eq!(user.get_client_rect(replacement), Ok(Rect::new(0, 0, 176, 110)));
    user.show_window_mode(replacement, ShowWindowMode::Open).unwrap();
    assert_eq!(user.get_window_rect(replacement), Ok(normal));
    assert_eq!(user.get_client_rect(replacement), Ok(Rect::new(0, 0, 78, 65)));
    user.set_window_data(first, 0).unwrap();
    assert!(user.open_icon(first).unwrap());
    assert_eq!(user.get_client_rect(first), Ok(Rect::new(0, 0, 78, 65)));
}

#[test]
fn fullscreen_notifies_popups_of_other_owners() {
    let mut user = User::new(240, 120);
    let class = user.register_class(b"ZoomPopup", Class {
        procedure: |user, message| {
            if message.id == WM_SHOWWINDOW && matches!(message.lparam, SW_OTHERZOOM | SW_OTHERUNZOOM) {
                let window = message.window.unwrap();
                let showing = message.lparam == SW_OTHERUNZOOM;
                assert_eq!(message.wparam, u32::from(showing));
                assert_eq!(user.is_window_visible(window), !showing);
                let history = user.window_data(window).unwrap();
                user.set_window_data(window, history * 10 + message.lparam as u32).unwrap();
                if user.get_window_text(window) == Ok(&b"Keep visible"[..]) {
                    return 0;
                }
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let spec = WindowSpec {
        class,
        parent: None,
        rect: Rect::new(10, 10, 90, 60),
        title: b"",
        visible: true,
    };
    let fullscreen = user.create_window(spec).unwrap();
    let peer = user.create_window(spec).unwrap();
    let icon = user.create_window(spec).unwrap();
    let disabled_icon = user.create_window(spec).unwrap();
    user.close_window(icon).unwrap();
    user.close_window(disabled_icon).unwrap();
    user.enable_window(disabled_icon, false).unwrap();

    let associated = user.create_popup_window(spec, Some(fullscreen)).unwrap();
    let independent = user.create_popup_window(spec, None).unwrap();
    let other = user.create_popup_window(spec, Some(peer)).unwrap();
    let keep_visible = user.create_popup_window(WindowSpec { title: b"Keep visible", ..spec }, Some(peer)).unwrap();
    let hidden = WindowSpec { visible: false, ..spec };
    let already_hidden = user.create_popup_window(hidden, Some(peer)).unwrap();
    let iconic_hidden = user.create_popup_window(hidden, Some(icon)).unwrap();
    let disabled_icon_hidden = user.create_popup_window(hidden, Some(disabled_icon)).unwrap();

    assert_eq!(user.show_window_mode(fullscreen, ShowWindowMode::Fullscreen), Ok(true));
    assert!(!user.is_window_visible(other));
    assert!(user.is_window_visible(keep_visible));
    assert_eq!(user.window_data(other), Ok(2));
    assert_eq!(user.window_data(keep_visible), Ok(2));
    assert!(user.is_window_visible(associated));
    assert!(user.is_window_visible(independent));
    assert!(!user.is_window_visible(already_hidden));

    user.send_message(fullscreen, WM_SYSCOMMAND, SC_ZOOM, 0).unwrap();
    assert!(user.is_window_visible(other));
    assert_eq!(user.window_data(other), Ok(24));
    assert_eq!(user.window_data(keep_visible), Ok(2));
    assert_eq!(user.window_data(associated), Ok(0));
    assert_eq!(user.window_data(independent), Ok(0));
    assert!(user.is_window_visible(already_hidden));
    assert_eq!(user.window_data(already_hidden), Ok(4));
    assert!(!user.is_window_visible(iconic_hidden));
    assert_eq!(user.window_data(iconic_hidden), Ok(0));
    assert!(user.is_window_visible(disabled_icon_hidden));
    assert_eq!(user.window_data(disabled_icon_hidden), Ok(4));
}

#[test]
fn fullscreen_notifies_open_tiled_peers_with_full_client_dimensions() {
    let mut user = User::new(180_000, 110);
    let class = user
        .register_class(
            b"Zoom peer",
            Class {
                procedure: |user, msg| {
                    if msg.id == WM_SIZE && matches!(msg.wparam, SIZEZOOMSHOW | SIZEZOOMHIDE) {
                        let peer = msg.window.unwrap();
                        assert_eq!(msg.client_point, Point::new(80_000, 65));
                        assert!(user.is_window_visible(peer));
                        let sequence = user.window_data(peer).unwrap();
                        user.set_window_data(peer, sequence * 10 + msg.wparam)
                            .unwrap();
                    }
                    user.def_window_proc(msg)
                },
            },
        )
        .unwrap();
    let spec = WindowSpec {
        class,
        parent: None,
        rect: Rect::new(10, 10, 80_010, 75),
        title: b"",
        visible: true,
    };
    let peer = user.create_window(spec).unwrap();
    let zoom = user
        .create_window(WindowSpec {
            visible: false,
            ..spec
        })
        .unwrap();
    let replacement = user
        .create_window(WindowSpec {
            visible: false,
            ..spec
        })
        .unwrap();
    let child = user
        .create_window(WindowSpec {
            parent: Some(peer),
            ..spec
        })
        .unwrap();
    let popup = user.create_popup_window(spec, Some(peer)).unwrap();
    let icon = user.create_window(spec).unwrap();
    user.close_window(icon).unwrap();

    assert_eq!(
        user.show_window_mode(zoom, ShowWindowMode::Fullscreen),
        Ok(false)
    );
    assert_eq!(user.window_data(peer), Ok(4));
    assert_eq!(
        user.show_window_mode(zoom, ShowWindowMode::Fullscreen),
        Ok(true)
    );
    assert_eq!(
        user.show_window_mode(replacement, ShowWindowMode::Swap(zoom)),
        Ok(false)
    );
    assert_eq!(user.window_data(peer), Ok(4));
    user.show_window(replacement, false).unwrap();
    user.show_window(replacement, true).unwrap();
    assert_eq!(user.window_data(peer), Ok(434));
    user.close_window(replacement).unwrap();
    assert_eq!(user.window_data(peer), Ok(4343));
    user.show_window_mode(replacement, ShowWindowMode::Fullscreen)
        .unwrap();
    user.destroy_window(replacement).unwrap();
    assert_eq!(user.window_data(peer), Ok(434343));
    for window in [child, popup, icon, zoom] {
        assert_eq!(user.window_data(window), Ok(0));
    }
}

#[test]
fn closing_notifies_the_window_before_iconizing_and_rechecks_after_callback() {
    let mut user = User::new(240, 150);
    let class = user.register_class(b"CloseNotify", Class {
        procedure: |user, message| {
            let window = message.window.unwrap();
            if message.id == WM_SHOWWINDOW && message.wparam == 0 {
                assert_eq!(message.lparam, 0);
                assert!(!user.is_iconic(window));
                assert_eq!(user.close_window(window), Ok(false));
                if user.window_data(window).unwrap() == 1 {
                    user.destroy_window(window).unwrap();
                } else {
                    user.set_window_data(window, 2).unwrap();
                }
                return 0;
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let spec = WindowSpec { class, parent: None, rect: Rect::new(0, 0, 100, 80),
        title: b"Window", visible: true };
    let window = user.create_window(spec).unwrap();
    assert_eq!(user.close_window(window), Ok(true));
    assert!(user.is_iconic(window));
    assert_eq!(user.window_data(window), Ok(2));
    user.open_icon(window).unwrap();
    user.set_window_data(window, 1).unwrap();
    assert_eq!(user.close_window(window), Ok(false));
    assert!(!user.is_window(window));
}

#[test]
fn swap_notifies_the_hidden_replacement_before_committing_layout() {
    let mut user = User::new(240, 150);
    let class = user.register_class(b"SwapNotify", Class {
        procedure: |user, message| {
            if message.id == WM_SHOWWINDOW && message.wparam == 1 && message.lparam == 0 {
                let window = message.window.unwrap();
                if user.get_window_text(window).unwrap() == b"Replacement" {
                    assert!(!user.is_window_visible(window));
                    let old = user.find_window(None, Some(b"Old")).unwrap();
                    user.destroy_window(old).unwrap();
                }
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let spec = WindowSpec { class, parent: None, rect: Rect::new(0, 0, 90, 60),
        title: b"Old", visible: true };
    let old = user.create_window(spec).unwrap();
    let replacement = user.create_window(WindowSpec {
        title: b"Replacement", visible: false, ..spec
    }).unwrap();
    assert_eq!(user.show_window_mode(replacement, ShowWindowMode::Swap(old)), Ok(false));
    assert!(!user.is_window(old));
    assert!(!user.is_window_visible(replacement));
}

#[test]
fn peer_size_callback_skips_only_the_named_window_and_continues_after_zero_reply() {
    let mut user = User::new(200_000, 120);
    let class = user.register_class(b"Size callback", Class {
        procedure: |user, message| {
            if message.id == WM_SIZE && message.wparam == 0x1234_5679 {
                let window = message.window.unwrap();
                assert_eq!(message.client_point, Point::new(90_001, 51));
                user.set_window_data(window, message.wparam).unwrap();
                return 0;
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(9, 8, 90_009, 59), title: b"", visible: false,
    }).unwrap();
    user.set_windows_hook(WH_CALLWNDPROC, Some(|_, message, _| {
        assert_eq!((message.id, message.wparam), (WM_SIZE, 0x1234_5678));
        assert_eq!(message.client_point, Point::new(90_000, 51));
        message.client_point.x += 1;
        message.wparam += 1;
        false
    })).unwrap();
    assert!(user.notify_peer_size(window, Some(window), 0x1234_5678));
    assert_eq!(user.window_data(window), Ok(0));
    assert!(user.notify_peer_size(window, None, 0x1234_5678));
    assert_eq!(user.window_data(window), Ok(0x1234_5679));
}
