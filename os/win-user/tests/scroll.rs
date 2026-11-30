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
        title: b"",
        visible: true,
    })
    .unwrap()
}

#[test]
fn scroll_copies_visible_source_and_invalidates_unavailable_pixels() {
    let mut user = User::new(24, 10);
    let class = user
        .register_class(
            b"Panel",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let panel = window(&mut user, class, None, Rect::new(0, 0, 16, 8));
    let cover = window(&mut user, class, None, Rect::new(5, 0, 8, 8));
    user.validate_rect(panel, None).unwrap();
    user.validate_rect(cover, None).unwrap();
    user.invalidate_rect(panel, Some(Rect::new(9, 0, 10, 8)), false)
        .unwrap();

    let mut pixels = [0; 24 * 10];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(24, 10, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let color = |x| ColorRef::rgb(x as u8 * 10, 20, 40);
    for x in 0..16 {
        for y in 0..8 {
            gdi.set_pixel(dc, Point::new(x, y), color(x)).unwrap();
        }
    }
    let initial_clip = gdi.clip_box(dc).unwrap();
    gdi.set_viewport_origin(dc, Point::new(1, 1)).unwrap();
    user.scroll_window(
        panel,
        ScrollWindowSpec {
            delta: Point::new(2, 0),
            area: Some(Rect::new(0, 0, 16, 8)),
            clip: Some(Rect::new(2, 0, 14, 8)),
        },
        &mut gdi,
        dc,
    )
    .unwrap();
    assert_eq!(gdi.viewport_origin(dc), Ok(Point::new(1, 1)));
    gdi.set_viewport_origin(dc, Point::default()).unwrap();
    assert_eq!(gdi.clip_box(dc), Ok(initial_clip));
    for (x, source) in [
        (0, 0),
        (1, 1),
        (2, 0),
        (3, 1),
        (4, 2),
        (5, 5),
        (6, 6),
        (7, 7),
        (8, 8),
        (9, 9),
        (10, 8),
        (11, 11),
        (12, 10),
        (13, 11),
        (14, 14),
        (15, 15),
    ] {
        assert_eq!(
            gdi.get_pixel(dc, Point::new(x, 2)),
            Ok(color(source)),
            "x = {x}"
        );
    }
    let damage = user.begin_paint(panel).unwrap();
    assert!(damage.erase_background);
    for x in 0..16 {
        assert_eq!(
            damage.visible_region().contains(Point::new(x, 2)),
            matches!(x, 8 | 9 | 11)
        );
    }
    assert_eq!(user.get_update_rect(cover), Ok(None));
}

#[test]
fn whole_window_scroll_moves_children_and_caret_after_successful_copy() {
    let mut user = User::new(60, 50);
    let class = user
        .register_class(
            b"Panel",
            Class {
                procedure: |user, message| {
                    if message.id == WM_MOVE {
                        let point = message.client_point;
                        user.set_window_data(
                            message.window.unwrap(),
                            (point.x as u32) << 16 | point.y as u32,
                        )
                        .unwrap();
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let panel = window(&mut user, class, None, Rect::new(4, 3, 54, 43));
    let child = window(&mut user, class, Some(panel), Rect::new(8, 8, 15, 15));
    let grandchild = window(&mut user, class, Some(child), Rect::new(1, 1, 3, 3));
    let mut pixels = [0; 60 * 50];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(60, 50, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    user.create_caret(
        panel,
        CaretShape::Solid {
            width: 1,
            height: 1,
        },
        &gdi,
    )
    .unwrap();
    user.set_caret_pos(Point::new(18, 5)).unwrap();
    assert!(user.show_caret(Some(panel)));
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(panel, gdi, dc, |gdi, dc, _| {
            gdi.pat_blt(dc, Rect::new(0, 0, 50, 40), Rop3::WHITENESS)
        })
        .unwrap();
    };
    paint(&mut user, &mut gdi);
    user.validate_rect(child, None).unwrap();
    user.validate_rect(grandchild, None).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(22, 8)), Ok(ColorRef::BLACK));
    user.advance_time(10).unwrap();
    assert_eq!(user.caret_blink_timeout(), Some(490));
    let spec = ScrollWindowSpec {
        delta: Point::new(3, 2),
        area: None,
        clip: None,
    };
    let stale_dc = gdi.create_compatible_dc().unwrap();
    gdi.delete_dc(stale_dc).unwrap();
    assert!(user.scroll_window(panel, spec, &mut gdi, stale_dc).is_err());
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(12, 11, 19, 18)));
    assert_eq!(user.get_update_rect(panel), Ok(None));
    assert_eq!(user.get_caret_pos(), Some(Point::new(18, 5)));

    user.scroll_window(panel, spec, &mut gdi, dc).unwrap();
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(15, 13, 22, 20)));
    assert_eq!(
        user.get_window_rect(grandchild),
        Ok(Rect::new(16, 14, 18, 16))
    );
    assert_eq!(user.window_data(child), Ok((11 << 16) | 10));
    assert_eq!(user.window_data(grandchild), Ok(0));
    assert!(user.get_update_rect(child).unwrap().is_some());
    assert!(user.get_update_rect(grandchild).unwrap().is_some());
    assert_eq!(user.get_caret_pos(), Some(Point::new(21, 7)));
    assert_eq!(user.caret_blink_timeout(), Some(490));
    assert_eq!(gdi.get_pixel(dc, Point::new(25, 10)), Ok(ColorRef::WHITE));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(12, 11)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(22, 8)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(25, 10)), Ok(ColorRef::BLACK));
}
