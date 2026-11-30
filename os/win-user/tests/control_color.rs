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
    assert_eq!(gdi.get_pixel(screen, Point::new(6, 6)), Ok(ink));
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
