use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi};
use dcpu32_win_user::*;

#[test]
fn a_palette_change_is_atomic_and_notifies_top_level_windows_once() {
    let mut user = User::new(64, 48);
    let class = user
        .register_class(
            b"Palette",
            Class {
                procedure: |user, msg| {
                    if msg.id == WM_SYSCOLORCHANGE {
                        assert_eq!((msg.wparam, msg.lparam), (0, 0));
                        assert_eq!(user.get_sys_color(COLOR_MENU), ColorRef::rgb(10, 20, 30));
                        assert_eq!(
                            user.get_sys_color(COLOR_WINDOWTEXT),
                            ColorRef::rgb(40, 50, 60)
                        );
                        let window = msg.window.unwrap();
                        user.set_window_data(window, user.window_data(window).unwrap() + 1)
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
        rect: Rect::new(0, 0, 20, 20),
        title: b"",
        visible: true,
    };
    let parent = user.create_window(spec).unwrap();
    let popup = user
        .create_popup_window(
            WindowSpec {
                visible: false,
                ..spec
            },
            Some(parent),
        )
        .unwrap();
    let child = user
        .create_window(WindowSpec {
            parent: Some(parent),
            ..spec
        })
        .unwrap();
    user.validate_rect(parent, None).unwrap();
    assert_eq!(user.get_sys_color(COLOR_MENU), ColorRef::WHITE);
    assert_eq!(
        user.get_sys_color(COLOR_BACKGROUND),
        ColorRef::rgb(128, 128, 128)
    );
    assert_eq!(user.get_sys_color(-1), ColorRef::BLACK);
    assert_eq!(
        user.set_sys_colors(&[(COLOR_MENU, ColorRef::BLACK), (10, ColorRef::WHITE)]),
        Err(Error::InvalidParameter)
    );
    assert_eq!(user.get_sys_color(COLOR_MENU), ColorRef::WHITE);
    assert_eq!(user.get_update_rect(parent), Ok(None));
    user.set_sys_colors(&[
        (COLOR_MENU, ColorRef::BLACK),
        (COLOR_MENU, ColorRef::rgb(10, 20, 30)),
        (COLOR_WINDOWTEXT, ColorRef::rgb(40, 50, 60)),
    ])
    .unwrap();
    assert_eq!(user.window_data(parent), Ok(1));
    assert_eq!(user.window_data(popup), Ok(1));
    assert_eq!(user.window_data(child), Ok(0));
    assert_eq!(user.get_update_rect(parent), Ok(Some(spec.rect)));
}

#[test]
fn system_colors_reach_desktop_menu_and_scrollbar_pixels_in_rgb() {
    let mut user = User::new(64, 54);
    let class = user
        .register_class(
            b"Palette",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let parent = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(6, 4, 60, 48),
            title: b"",
            visible: true,
        })
        .unwrap();
    user.set_system_menu_enabled(parent, true).unwrap();
    let scrollbar = user
        .create_scrollbar(ScrollBarSpec {
            parent,
            rect: Rect::new(2, 2, 48, 12),
            visible: true,
            id: 1,
            orientation: ScrollOrientation::Horizontal,
        })
        .unwrap();
    let desktop = ColorRef::rgb(10, 20, 30);
    let menu = ColorRef::rgb(40, 50, 60);
    let track = ColorRef::rgb(70, 80, 90);
    user.set_sys_colors(&[
        (COLOR_BACKGROUND, desktop),
        (COLOR_MENU, menu),
        (COLOR_SCROLLBAR, track),
    ])
    .unwrap();
    let mut pixels = vec![0; 64 * 54];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(64, 54, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.paint(WindowHandle::DESKTOP, &mut gdi, display, |_, _, _| Ok(()))
        .unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(50, 40)),
        Ok(ColorRef::BLACK)
    );
    user.draw_menu_bar(parent, &mut gdi, display).unwrap();
    user.paint(scrollbar, &mut gdi, display, |_, _, _| unreachable!())
        .unwrap();
    let track_sample = user.client_to_screen(scrollbar, Point::new(25, 5)).unwrap();
    assert_eq!(gdi.get_pixel(display, Point::new(1, 1)), Ok(desktop));
    assert_eq!(gdi.get_pixel(display, Point::new(52, 6)), Ok(menu));
    assert_eq!(gdi.get_pixel(display, track_sample), Ok(track));

    user.set_sys_colors(&[(COLOR_BACKGROUND, ColorRef::WHITE)])
        .unwrap();
    let paint = user
        .begin_paint_dc(WindowHandle::DESKTOP, &mut gdi, display)
        .unwrap();
    assert!(!paint.erase_background);
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(
        gdi.get_pixel(display, Point::new(1, 1)),
        Ok(ColorRef::WHITE)
    );
    assert_eq!(
        gdi.get_pixel(display, Point::new(50, 40)),
        Ok(ColorRef::BLACK)
    );
}
