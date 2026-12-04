use dcpu32_gdi::{BrushHandle, ColorRef, DeviceProfile, Gdi, Object};
use dcpu32_win_user::*;

fn create_edit(user: &mut User, procedure: WindowProc) -> (WindowHandle, WindowHandle) {
    let class = user
        .register_class(b"ColorParent", Class { procedure })
        .unwrap();
    let parent = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 80, 50),
            title: b"",
            visible: true,
        })
        .unwrap();
    let child = user
        .create_edit(EditSpec {
            parent,
            rect: Rect::new(4, 4, 52, 24),
            visible: true,
            text: b"A",
            id: 0x1_4321,
        })
        .unwrap();
    (parent, child)
}

#[test]
fn direct_edit_control_color_returns_a_brush_and_scoped_paint_releases_its_own() {
    let mut user = User::new(80, 50);
    let (parent, edit) = create_edit(&mut user, |user, message| {
        if message.id == WM_CTLCOLOR {
            return user.dispatch_message(Message { window: message.source_window, ..message }).unwrap();
        }
        user.def_window_proc(message)
    });
    let mut pixels = [0; 80 * 50];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 50, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let query = Message::window(edit, WM_CTLCOLOR, dc.raw(), ControlColor::Edit as i32);
    assert_eq!(
        user.dispatch_message_on_display(query, &mut gdi, dc),
        Ok(BrushHandle::WHITE.raw() as i32),
    );
    assert_eq!(gdi.background_color(dc), Ok(ColorRef::WHITE));
    gdi.delete_object(Object::Brush(BrushHandle::WHITE)).unwrap();
    assert_eq!(gdi.brush_from_raw(BrushHandle::WHITE.raw()), Ok(BrushHandle::WHITE));

    let ink = ColorRef::rgb(3, 5, 7);
    let paper = ColorRef::rgb(11, 13, 17);
    user.send_message(edit, EM_SETCOLOR, 0, ink.raw() as i32).unwrap();
    user.send_message(edit, EM_SETCOLOR, 1, paper.raw() as i32).unwrap();
    let raw = user.dispatch_message_on_display(query, &mut gdi, dc).unwrap() as u32;
    let brush = gdi.brush_from_raw(raw).unwrap();
    assert_ne!(brush, BrushHandle::WHITE);
    assert_eq!(gdi.text_color(dc), Ok(ink));
    assert_eq!(gdi.background_color(dc), Ok(paper));
    assert_eq!(gdi.brush_origin(dc), Ok(user.client_to_screen(edit, Point::default()).unwrap()));
    let rect = Rect::new(0, 0, 2, 2);
    dcpu32_win_user::rects::fill_rect(&mut gdi, dc, rect, brush).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::default()), Ok(paper));
    gdi.delete_object(Object::Brush(brush)).unwrap();
    assert_eq!(gdi.brush_from_raw(raw), Err(dcpu32_gdi::Error::InvalidHandle));
    let bad_query = Message::window(edit, WM_CTLCOLOR, u32::MAX, ControlColor::Edit as i32);
    assert_eq!(user.dispatch_message_on_display(bad_query, &mut gdi, dc), Ok(0));
    assert_eq!(gdi.background_color(dc), Ok(paper));

    for recipient in [edit, parent].into_iter().cycle().take(129) {
        user.paint_rect(recipient, edit, &mut gdi, dc, rect, PaintBrush::Control(ControlColor::Edit)).unwrap();
    }
    assert_eq!(gdi.get_pixel(dc, Point::default()), Ok(paper));
}

#[test]
fn edit_colors_use_oem_selector_and_default_marker() {
    let mut user = User::new(80, 50);
    let (parent, edit) = create_edit(&mut user, |user, message| {
        if message.id == WM_CTLCOLOR {
            let recipient = message.window.unwrap();
            return match user.window_data(recipient).unwrap() {
                0 => 0,
                1 => {
                    let child = message.source_window.unwrap();
                    user.dispatch_message(Message { window: Some(child), ..message }).unwrap()
                }
                brush => {
                    user.set_control_colors(
                        message.source_window.unwrap(), message.wparam,
                        ColorRef::rgb(11, 22, 33), ColorRef::rgb(44, 55, 66),
                    ).unwrap();
                    brush as i32
                }
            };
        }
        user.def_window_proc(message)
    });
    let mut pixels = [0; 80 * 50];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 50, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = gdi.create_raster_font(dcpu32_gdi::font::RasterFont::parse(
        include_bytes!("../../gdi/tests/fixtures/probe.fnt"),
    ).unwrap()).unwrap();
    gdi.select_font(dc, font).unwrap();
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.invalidate_rect(edit, None, true).unwrap();
        user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
        (gdi.get_pixel(dc, Point::new(4, 4)).unwrap(), gdi.get_pixel(dc, Point::new(20, 6)).unwrap())
    };
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_update_rect(edit), Ok(None));
    let ink = ColorRef::rgb(12, 34, 56);
    let paper = ColorRef::rgb(78, 123, 167);
    assert_eq!(user.send_message(edit, EM_SETCOLOR, 0, ink.raw() as i32), Ok(0));
    assert_eq!(user.send_message(edit, EM_SETCOLOR, 9, paper.raw() as i32), Ok(0));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert_eq!(paint(&mut user, &mut gdi), (ink, paper));
    user.set_window_data(parent, 1).unwrap();
    assert_eq!(paint(&mut user, &mut gdi), (ink, paper));
    let parent_paper = ColorRef::rgb(44, 55, 66);
    let brush = gdi.create_solid_brush(parent_paper).unwrap();
    user.set_window_data(parent, brush.raw()).unwrap();
    assert_eq!(paint(&mut user, &mut gdi), (ColorRef::rgb(11, 22, 33), parent_paper));
    user.set_window_data(parent, 0).unwrap();
    assert_eq!(user.send_message(edit, EM_SETCOLOR, 0, 0x01000000), Ok(0));
    assert_eq!(paint(&mut user, &mut gdi), (user.get_sys_color(COLOR_WINDOWTEXT), paper));
    assert_eq!(user.send_message(edit, EM_SETCOLOR, 1, -1), Ok(0));
    assert_eq!(paint(&mut user, &mut gdi), (
        user.get_sys_color(COLOR_WINDOWTEXT), user.get_sys_color(COLOR_WINDOW),
    ));
}

#[test]
fn parent_returns_a_borrowed_brush_and_changes_control_text_color() {
    let mut user = User::new(80, 50);
    let ink = ColorRef::rgb(40, 70, 90);
    let (parent, child) = create_edit(&mut user, |user, message| {
        if message.id == WM_CTLCOLOR {
            assert_eq!(message.lparam, ControlColor::Edit as i32);
            let source = message.source_window.unwrap();
            let recipient = message.window.unwrap();
            assert_eq!(user.get_parent(source), Ok(Some(recipient)));
            user.set_control_colors(
                source,
                message.wparam,
                ColorRef::rgb(40, 70, 90),
                ColorRef::WHITE,
            )
            .unwrap();
            return user.window_data(recipient).unwrap() as i32;
        }
        user.def_window_proc(message)
    });
    let mut pixels = vec![0; 80 * 50];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 50, &mut pixels).unwrap();
    let screen = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = gdi
        .create_raster_font(
            dcpu32_gdi::font::RasterFont::parse(include_bytes!(
                "../../gdi/tests/fixtures/probe.fnt"
            ))
            .unwrap(),
        )
        .unwrap();
    gdi.select_font(screen, font).unwrap();
    let original_text = gdi.text_color(screen).unwrap();
    let background = ColorRef::rgb(110, 120, 130);
    let brush = gdi.create_solid_brush(background).unwrap();
    user.set_window_data(parent, brush.raw()).unwrap();
    assert_eq!(
        user.get_control_brush(child, ControlColor::Edit, &mut gdi, screen),
        Ok(Some(brush))
    );
    assert_eq!(gdi.text_color(screen), Ok(ink));
    gdi.set_text_color(screen, original_text).unwrap();
    assert_eq!(
        user.set_control_colors(child, screen.raw(), ink, background),
        Err(Error::InvalidParameter)
    );
    user.paint(child, &mut gdi, screen, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(gdi.get_pixel(screen, Point::new(4, 4)), Ok(ink));
    assert_eq!(gdi.get_pixel(screen, Point::new(20, 6)), Ok(background));
    assert_eq!(gdi.text_color(screen), Ok(original_text));

    gdi.delete_object(Object::Brush(brush)).unwrap();
    assert_eq!(
        user.get_control_brush(child, ControlColor::Edit, &mut gdi, screen),
        Err(dcpu32_gdi::Error::InvalidHandle.into())
    );
    user.invalidate_rect(child, None, true).unwrap();
    user.paint(child, &mut gdi, screen, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(
        gdi.get_pixel(screen, Point::new(20, 6)),
        Ok(ColorRef::WHITE)
    );

    user.set_window_data(parent, BrushHandle::NULL.raw())
        .unwrap();
    gdi.set_pixel(screen, Point::new(20, 6), background)
        .unwrap();
    user.invalidate_rect(child, None, true).unwrap();
    user.paint(child, &mut gdi, screen, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(gdi.get_pixel(screen, Point::new(20, 6)), Ok(background));
}

#[test]
fn dialog_background_requests_its_own_brush_for_the_update_dc() {
    use dcpu32_win_user::resources::{ResourceId, Resources};

    let resources = Resources::parse(include_bytes!("fixtures/dialog.ne")).unwrap();
    let mut user = User::new(720, 348);
    let (owner, _) = create_edit(&mut user, |user, message| {
        assert_ne!(message.id, WM_CTLCOLOR);
        user.def_window_proc(message)
    });
    let dialog = user.create_dialog(&resources, ResourceId::Number(9), DialogSpec {
        owner: Some(owner), units: DialogUnits::new(8, 14).unwrap(), procedure: Some(|user, message| {
            if message.id == WM_CTLCOLOR {
                let dialog = message.window.unwrap();
                assert_eq!(message.source_window, Some(dialog));
                assert_eq!(message.lparam, ControlColor::Dialog as i32);
                user.set_window_data(dialog, message.wparam).unwrap();
                user.set_dialog_message_result(dialog, BrushHandle::GRAY.raw() as i32).unwrap();
                return 1;
            }
            0
        }),
    }).unwrap().unwrap();
    let mut pixels = vec![0; 720 * 348];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(720, 348, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let rect = Rect::new(1, 1, 2, 2);
    let sample = user.client_to_screen(dialog, Point::new(1, 1)).unwrap();
    let outside = user.client_to_screen(dialog, Point::new(2, 1)).unwrap();
    for api in 0..3 {
        user.validate_rect(dialog, None).unwrap();
        user.invalidate_rect(dialog, Some(rect), true).unwrap();
        user.set_window_data(dialog, 0).unwrap();
        gdi.set_pixel(display, sample, ColorRef::BLACK).unwrap();
        match api {
            0 => {
                assert_eq!(user.get_update_rect_with_erase(dialog, true, &mut gdi, display), Ok(Some(rect)));
                assert_eq!(user.get_update_rect(dialog), Ok(Some(rect)));
            }
            1 => {
                let paint = user.begin_paint_dc(dialog, &mut gdi, display).unwrap();
                assert_eq!(user.window_data(dialog), Ok(paint.dc().raw()));
                assert!(!paint.erase_background);
                user.end_paint(&paint, &mut gdi).unwrap();
            }
            _ => user.paint(dialog, &mut gdi, display, |_, _, paint| {
                assert!(!paint.erase_background);
                Ok(())
            }).unwrap(),
        }
        assert_ne!(user.window_data(dialog), Ok(0));
        assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::rgb(128, 128, 128)));
        assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::BLACK));
    }
    let dc = user.get_dc(Some(dialog), &mut gdi, display).unwrap();
    gdi.intersect_clip_rect(dc, rect).unwrap();
    gdi.set_pixel(display, sample, ColorRef::BLACK).unwrap();
    let erase = Message::window(dialog, WM_ERASEBKGND, dc.raw(), 0);
    assert_eq!(user.dispatch_message_on_display(erase, &mut gdi, display), Ok(1));
    assert_eq!(user.window_data(dialog), Ok(dc.raw()));
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::rgb(128, 128, 128)));
    assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::BLACK));
    assert_eq!(user.dispatch_message_on_display(Message { wparam: 0, ..erase }, &mut gdi, display), Ok(0));
    assert!(user.release_dc(Some(dialog), dc, &mut gdi).unwrap());
}

#[test]
fn listbox_erase_uses_the_parent_brush_and_respects_the_client_dc_clip() {
    let mut user = User::new(80, 50);
    let (parent, _) = create_edit(&mut user, |user, message| {
        if message.id == WM_CTLCOLOR {
            let child = message.source_window.unwrap();
            assert_eq!(message.lparam, ControlColor::ListBox as i32);
            assert_eq!(user.get_parent(child), Ok(message.window));
            user.set_window_data(child, message.wparam).unwrap();
            return BrushHandle::GRAY.raw() as i32;
        }
        user.def_window_proc(message)
    });
    let list = user.create_listbox(ListBoxSpec {
        parent,
        rect: Rect::new(4, 25, 52, 48),
        visible: true,
        id: 2,
        style: ListBoxStyle::default(),
    }).unwrap();
    let mut pixels = [0; 80 * 50];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 50, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let rect = Rect::new(1, 1, 2, 2);
    let sample = user.client_to_screen(list, Point::new(1, 1)).unwrap();
    let outside = user.client_to_screen(list, Point::new(2, 1)).unwrap();
    let gray = ColorRef::rgb(128, 128, 128);

    let dc = user.get_dc(Some(list), &mut gdi, display).unwrap();
    gdi.intersect_clip_rect(dc, rect).unwrap();
    let erase = Message::window(list, WM_ERASEBKGND, dc.raw(), 0);
    assert_eq!(user.dispatch_message_on_display(erase, &mut gdi, display), Ok(1));
    assert_eq!(user.window_data(list), Ok(dc.raw()));
    assert_eq!(gdi.get_pixel(display, sample), Ok(gray));
    assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::BLACK));
    assert!(user.release_dc(Some(list), dc, &mut gdi).unwrap());

    gdi.set_pixel(display, sample, ColorRef::BLACK).unwrap();
    user.validate_rect(list, None).unwrap();
    user.invalidate_rect(list, Some(rect), true).unwrap();
    let paint = user.begin_paint_dc(list, &mut gdi, display).unwrap();
    assert!(!paint.erase_background);
    assert_eq!(user.window_data(list), Ok(paint.dc().raw()));
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(gray));
    assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::BLACK));
}

#[test]
fn listbox_realizes_and_releases_the_default_brush_for_both_color_requests() {
    let mut user = User::new(80, 50);
    let (parent, _) = create_edit(&mut user, |user, message| {
        let reply = user.def_window_proc(message);
        if message.id == WM_CTLCOLOR {
            let list = message.source_window.unwrap();
            assert_eq!(message.lparam, ControlColor::ListBox as i32);
            assert_ne!(reply, 0);
            user.set_window_data(list, user.window_data(list).unwrap() + 1).unwrap();
        }
        reply
    });
    let list = user.create_listbox(ListBoxSpec {
        parent,
        rect: Rect::new(4, 25, 52, 48),
        visible: true,
        id: 2,
        style: ListBoxStyle::default(),
    }).unwrap();
    let background = ColorRef::rgb(11, 55, 121);
    user.set_sys_colors(&[(COLOR_WINDOW, background)]).unwrap();
    let mut pixels = [0; 80 * 50];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 50, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = dcpu32_gdi::font::RasterFont::parse(
        include_bytes!("../../gdi/tests/fixtures/probe.fnt"),
    ).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    gdi.select_brush(dc, BrushHandle::BLACK).unwrap();
    let sample = user.client_to_screen(list, Point::new(1, 1)).unwrap();
    for paint in 1..=20 {
        user.invalidate_rect(list, None, true).unwrap();
        user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
        assert_eq!(user.window_data(list), Ok(paint * 2));
        assert_eq!(gdi.get_pixel(dc, sample), Ok(background));
        assert_eq!(gdi.select_brush(dc, BrushHandle::BLACK), Ok(BrushHandle::BLACK));
    }

    // Leave room for the first system brush and force the fill request to fail.
    let occupied: [_; 15] = core::array::from_fn(|_| gdi.create_solid_brush(background).unwrap());
    user.invalidate_rect(list, None, true).unwrap();
    assert_eq!(
        user.paint(list, &mut gdi, dc, |_, _, _| unreachable!()),
        Err(Error::Graphics(dcpu32_gdi::Error::Capacity)),
    );
    assert_eq!(gdi.select_brush(dc, BrushHandle::BLACK), Ok(BrushHandle::BLACK));
    let recovered = gdi.create_solid_brush(background).unwrap();
    gdi.delete_object(Object::Brush(recovered)).unwrap();
    for brush in occupied {
        gdi.delete_object(Object::Brush(brush)).unwrap();
    }
}

#[test]
fn listbox_selection_inverts_the_painted_parent_background() {
    let mut user = User::new(80, 50);
    let (parent, _) = create_edit(&mut user, |user, message| {
        if message.id == WM_CTLCOLOR {
            let child = message.source_window.unwrap();
            let parent = message.window.unwrap();
            assert_eq!(message.lparam, ControlColor::ListBox as i32);
            return match user.window_data(child).unwrap() {
                0 => {
                    user.set_window_data(child, 1).unwrap();
                    user.set_window_data(parent, message.wparam).unwrap();
                    BrushHandle::BLACK.raw() as i32
                }
                1 => {
                    assert_eq!(user.window_data(parent), Ok(message.wparam));
                    user.set_window_data(child, 2).unwrap();
                    BrushHandle::GRAY.raw() as i32
                }
                2 => {
                    user.send_message(child, WM_SETREDRAW, 0, 0).unwrap();
                    BrushHandle::BLACK.raw() as i32
                }
                _ => panic!("unexpected LISTBOX color request"),
            };
        }
        user.def_window_proc(message)
    });
    let list = user.create_listbox(ListBoxSpec {
        parent,
        rect: Rect::new(4, 18, 52, 48),
        visible: true,
        id: 2,
        style: ListBoxStyle::default(),
    }).unwrap();
    user.add_listbox_string(list, b"A").unwrap();
    user.add_listbox_string(list, b"A").unwrap();
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    let mut pixels = [0; 80 * 50];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 50, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = dcpu32_gdi::font::RasterFont::parse(
        include_bytes!("../../gdi/tests/fixtures/probe.fnt"),
    ).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(display, font).unwrap();
    gdi.select_brush(display, BrushHandle::WHITE).unwrap();
    user.paint(list, &mut gdi, display, |_, _, _| Ok(())).unwrap();
    assert_eq!(user.window_data(list), Ok(2));
    assert_eq!(gdi.select_brush(display, BrushHandle::WHITE), Ok(BrushHandle::WHITE));

    let selected = user.client_to_screen(list, Point::new(20, 1)).unwrap();
    let row_height = gdi.text_metrics(display).unwrap().height as i32;
    let unselected = user.client_to_screen(list, Point::new(20, row_height + 1)).unwrap();
    assert_eq!(gdi.get_pixel(display, selected), Ok(ColorRef::rgb(127, 127, 127)));
    assert_eq!(gdi.get_pixel(display, unselected), Ok(ColorRef::rgb(128, 128, 128)));
    let selected_glyph = user.client_to_screen(list, Point::new(2, 0)).unwrap();
    let unselected_glyph = user.client_to_screen(list, Point::new(2, row_height)).unwrap();
    assert_eq!(gdi.get_pixel(display, selected_glyph), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, unselected_glyph), Ok(ColorRef::BLACK));

    user.invalidate_rect(list, None, true).unwrap();
    let update = user.get_update_rect(list).unwrap();
    user.paint(list, &mut gdi, display, |_, _, _| Ok(())).unwrap();
    assert_eq!(user.get_update_rect(list), Ok(update));
    assert_eq!(gdi.get_pixel(display, selected), Ok(ColorRef::rgb(127, 127, 127)));
}

#[test]
fn popup_color_notifications_go_to_the_owner_or_to_the_popup_itself() {
    let mut user = User::new(80, 50);
    let class = user
        .register_class(
            b"ColorPopup",
            Class {
                procedure: |user, message| {
                    if message.id == WM_CTLCOLOR {
                        let recipient = message.window.unwrap();
                        let popup = message.source_window.unwrap();
                        assert_eq!(message.lparam, ControlColor::Dialog as i32);
                        assert_eq!(
                            recipient,
                            user.get_window_owner(popup).unwrap().unwrap_or(popup)
                        );
                        return BrushHandle::GRAY.raw() as i32;
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let spec = WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 25, 20),
        title: b"",
        visible: true,
    };
    let owner = user.create_window(spec).unwrap();
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    for owner in [Some(owner), None] {
        let popup = user.create_popup_window(spec, owner).unwrap();
        assert_eq!(
            user.get_control_brush(popup, ControlColor::Dialog, &mut gdi, dc),
            Ok(Some(BrushHandle::GRAY))
        );
    }
}

#[test]
fn paint_rect_uses_the_explicit_color_recipient_and_caller_dc() {
    let mut user = User::new(80, 50);
    let (_, edit) = create_edit(&mut user, |user, message| {
        assert_ne!(message.id, WM_CTLCOLOR);
        user.def_window_proc(message)
    });
    let class = user
        .register_class(
            b"PaintRecipient",
            Class {
                procedure: |user, message| {
                    if message.id == WM_CTLCOLOR {
                        let source = message.source_window.unwrap();
                        assert_ne!(user.get_parent(source), Ok(message.window));
                        assert_eq!(message.lparam, ControlColor::Reserved as i32);
                        return user.window_data(message.window.unwrap()).unwrap() as i32;
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let recipient = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(30, 30, 60, 40),
            title: b"",
            visible: true,
        })
        .unwrap();
    let mut pixels = [0; 8 * 8];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(8, 8, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    gdi.select_brush(dc, BrushHandle::BLACK).unwrap();
    gdi.intersect_clip_rect(dc, Rect::new(2, 0, 8, 8)).unwrap();
    let rect = Rect::new(1, 1, 4, 3);
    let brush = gdi.create_solid_brush(ColorRef::WHITE).unwrap();
    user.set_window_data(recipient, brush.raw()).unwrap();

    user.paint_rect(
        recipient,
        edit,
        &mut gdi,
        dc,
        rect,
        PaintBrush::Control(ControlColor::Reserved),
    )
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 1)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 1)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.bitmap_pixels(bitmap).unwrap()[9], ColorRef::BLACK.raw());
    assert_eq!(gdi.select_brush(dc, BrushHandle::WHITE), Ok(BrushHandle::BLACK));
    gdi.delete_object(Object::Brush(brush)).unwrap();

    for invalid in [0, u32::MAX] {
        user.set_window_data(recipient, invalid).unwrap();
        assert_eq!(
            user.paint_rect(
                recipient,
                edit,
                &mut gdi,
                dc,
                rect,
                PaintBrush::Control(ControlColor::Reserved),
            ),
            Err(dcpu32_gdi::Error::InvalidHandle.into()),
        );
    }
    user.paint_rect(
        recipient,
        edit,
        &mut gdi,
        dc,
        rect,
        PaintBrush::Brush(BrushHandle::BLACK),
    )
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 1)), Ok(ColorRef::BLACK));
}

#[test]
fn fill_window_uses_the_client_rect_and_defaults_to_the_target_procedure() {
    let mut user = User::new(80, 50);
    let class = user
        .register_class(
            b"FillTarget",
            Class {
                procedure: |user, message| {
                    if message.id == WM_CTLCOLOR {
                        assert_eq!(message.source_window, message.window);
                        assert_eq!(message.lparam, ControlColor::ScrollBar as i32);
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let target = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(20, 10, 26, 14),
            title: b"",
            visible: true,
        })
        .unwrap();
    let brush_color = ColorRef::rgb(11, 22, 33);
    let ink = ColorRef::rgb(40, 50, 60);
    let background = ColorRef::rgb(70, 80, 90);
    user.set_sys_colors(&[
        (COLOR_SCROLLBAR, brush_color),
        (COLOR_WINDOWFRAME, ink),
        (COLOR_CAPTIONTEXT, background),
    ])
    .unwrap();
    let mut pixels = [0; 8 * 8];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(8, 8, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.fill_window(None, target, &mut gdi, dc, PaintBrush::Control(ControlColor::ScrollBar))
        .unwrap();
    assert_eq!(gdi.text_color(dc), Ok(ink));
    assert_eq!(gdi.background_color(dc), Ok(background));
    assert_eq!(gdi.brush_origin(dc), Ok(Point::new(20, 10)));
    for (point, expected) in [
        (Point::new(0, 0), brush_color),
        (Point::new(5, 3), brush_color),
        (Point::new(6, 3), ColorRef::BLACK),
        (Point::new(5, 4), ColorRef::BLACK),
    ] {
        assert_eq!(gdi.get_pixel(dc, point), Ok(expected));
    }
}

#[test]
fn control_destruction_during_color_notification_skips_paint() {
    let mut user = User::new(80, 50);
    let (_, child) = create_edit(&mut user, |user, message| {
        if message.id == WM_CTLCOLOR {
            user.destroy_window(message.source_window.unwrap()).unwrap();
        }
        user.def_window_proc(message)
    });
    let mut pixels = vec![0; 80 * 50];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 50, &mut pixels).unwrap();
    let screen = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    assert_eq!(
        user.paint(child, &mut gdi, screen, |_, _, _| unreachable!()),
        Ok(())
    );
    assert!(!user.is_window(child));
}
