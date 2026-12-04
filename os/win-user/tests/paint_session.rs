use dcpu32_gdi::{BrushHandle, ColorRef, DeviceProfile, Gdi, Hatch, Region, Rop3};
use dcpu32_win_user::*;

#[test]
fn conversion_resize_paints_its_frame_before_frames_intersecting_its_old_bounds() {
    static FRAMES: std::sync::Mutex<Vec<WindowHandle>> = std::sync::Mutex::new(Vec::new());
    let mut user = User::new(80, 60);
    let class = user.register_class(b"conversion repaint", Class { procedure: |user, message| {
        if message.id == WM_NCPAINT {
            FRAMES.lock().unwrap().push(message.window.unwrap());
        }
        user.def_window_proc(message)
    }}).unwrap();
    let framed = |user: &mut User, top| user.create_window_with_frame(WindowSpec {
        class, parent: None, rect: Rect::new(3, top, 36, top + 8), title: b"", visible: true,
    }, WS_BORDER).unwrap();
    let unaffected = framed(&mut user, 2);
    let lower = framed(&mut user, 33);
    let upper = framed(&mut user, 37);
    let child = |user: &mut User, rect| user.create_window(WindowSpec {
        class, parent: Some(lower), rect, title: b"", visible: true,
    }).unwrap();
    let clipped = child(&mut user, Rect::new(0, 3, 8, 10));
    let outside = child(&mut user, Rect::new(12, 8, 20, 11));
    user.set_convert_window_height(30).unwrap();
    let converter = user.create_convert_window(class, 0).unwrap();
    user.show_convert_window(converter, 4).unwrap();
    for window in [unaffected, lower, upper, clipped, outside] {
        user.validate_rect(window, None).unwrap();
    }

    let mut pixels = [0; 80 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.set_convert_window_height_on_display(18, &mut gdi, display).unwrap();
    assert_eq!(*FRAMES.lock().unwrap(), [converter, upper, lower]);
    assert!(user.get_update_rect(lower).unwrap().is_some());
    assert_eq!(user.get_update_rect(clipped), Ok(Some(Rect::new(0, 0, 8, 3))));
    assert_eq!(user.get_update_rect(outside), Ok(None));
    assert_eq!(user.get_update_rect(unaffected), Ok(None));
    FRAMES.lock().unwrap().clear();
    user.set_convert_window_height_on_display(18, &mut gdi, display).unwrap();
    assert_eq!(*FRAMES.lock().unwrap(), [converter, upper]);
    FRAMES.lock().unwrap().clear();
    user.send_message(upper, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    assert_eq!(user.get_capture(), Some(upper));
    user.set_convert_window_height_on_display(18, &mut gdi, display).unwrap();
    assert_eq!(*FRAMES.lock().unwrap(), [converter]);
    user.release_capture();
    let paint = user.begin_paint_dc(upper, &mut gdi, display).unwrap();
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(*FRAMES.lock().unwrap(), [converter, upper]);
    FRAMES.lock().unwrap().clear();
    user.set_system_menu_enabled(unaffected, true).unwrap();
    user.send_message(unaffected, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    assert!(user.get_capture().is_some());
    user.set_convert_window_height_on_display(18, &mut gdi, display).unwrap();
    assert_eq!(*FRAMES.lock().unwrap(), [converter]);
    assert!(user.end_menu());
    let paint = user.begin_paint_dc(upper, &mut gdi, display).unwrap();
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(*FRAMES.lock().unwrap(), [converter, upper]);
    FRAMES.lock().unwrap().clear();
    user.show_convert_window(converter, 0).unwrap();
    user.set_convert_window_height_on_display(23, &mut gdi, display).unwrap();
    user.invalidate_rect(converter, None, true).unwrap();
    assert!(user.get_update_rect(converter).unwrap().is_some());
    user.set_convert_window_height_on_display(18, &mut gdi, display).unwrap();
    assert_eq!(user.get_update_rect(converter), Ok(None));
    assert!(FRAMES.lock().unwrap().is_empty());
}

#[test]
fn conversion_exposure_erases_only_neighbors_that_request_it_during_ncpaint() {
    static MESSAGES: std::sync::Mutex<Vec<(WindowHandle, u32)>> = std::sync::Mutex::new(Vec::new());
    let mut user = User::new(80, 60);
    let class = user.register_class(b"conversion erase", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        match message.id {
            WM_NCPAINT => {
                MESSAGES.lock().unwrap().push((window, message.id));
                user.def_window_proc(message);
                user.window_data(window).unwrap() as i32
            }
            WM_ERASEBKGND => {
                assert_ne!(message.wparam, 0);
                MESSAGES.lock().unwrap().push((window, message.id));
                1
            }
            _ => user.def_window_proc(message),
        }
    }}).unwrap();
    let frame = |user: &mut User, x| user.create_window_with_frame(WindowSpec {
        class, parent: None,
        rect: Rect::new(x, 28, x + 24, 40), title: b"", visible: true,
    }, WS_BORDER).unwrap();
    let requests_erase = frame(&mut user, 1);
    user.set_window_data(requests_erase, 1).unwrap();
    let defers_erase = frame(&mut user, 37);
    user.set_convert_window_height(30).unwrap();
    let converter = user.create_convert_window(class, 0).unwrap();
    user.set_window_data(converter, 1).unwrap();
    user.show_convert_window(converter, 4).unwrap();
    user.validate_rect(requests_erase, None).unwrap();
    user.validate_rect(defers_erase, None).unwrap();

    let mut pixels = [0; 80 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.set_convert_window_height_on_display(18, &mut gdi, display).unwrap();
    assert_eq!(*MESSAGES.lock().unwrap(), [
        (converter, WM_NCPAINT), (defers_erase, WM_NCPAINT),
        (requests_erase, WM_NCPAINT), (requests_erase, WM_ERASEBKGND),
    ]);
    assert!(user.get_update_rect(requests_erase).unwrap().is_some());
    MESSAGES.lock().unwrap().clear();
    for window in [requests_erase, defers_erase] {
        let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
        user.end_paint(&paint, &mut gdi).unwrap();
    }
    assert_eq!(*MESSAGES.lock().unwrap(), [(defers_erase, WM_ERASEBKGND)]);
}

#[test]
fn conversion_resize_sends_geometry_notifications_only_while_hidden() {
    static MESSAGES: std::sync::Mutex<Vec<(u32, Point)>> = std::sync::Mutex::new(Vec::new());
    let mut user = User::new(80, 60);
    let class = user.register_class(b"conversion notifications", Class { procedure: |user, message| {
        if matches!(message.id, WM_NCCALCSIZE | WM_MOVE | WM_SIZE | WM_NCPAINT) {
            MESSAGES.lock().unwrap().push((message.id, message.client_point));
        }
        user.def_window_proc(message)
    }}).unwrap();
    let window = user.create_convert_window(class, 0).unwrap();
    MESSAGES.lock().unwrap().clear();
    user.set_convert_window_height(24).unwrap();
    let client = user.get_client_rect(window).unwrap();
    assert_eq!(*MESSAGES.lock().unwrap(), [
        (WM_NCCALCSIZE, Point::default()),
        (WM_MOVE, user.client_to_screen(window, Point::default()).unwrap()),
        (WM_SIZE, Point::new(client.right, client.bottom)),
    ]);
    MESSAGES.lock().unwrap().clear();
    user.set_convert_window_height(24).unwrap();
    assert_eq!(*MESSAGES.lock().unwrap(), [
        (WM_NCCALCSIZE, Point::default()), (WM_SIZE, Point::new(client.right, client.bottom)),
    ]);

    user.show_convert_window(window, 4).unwrap();
    MESSAGES.lock().unwrap().clear();
    let mut pixels = [0; 80 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    for height in [30, 30] {
        user.set_convert_window_height_on_display(height, &mut gdi, display).unwrap();
        assert_eq!(*MESSAGES.lock().unwrap(), [
            (WM_NCCALCSIZE, Point::default()), (WM_NCPAINT, Point::default()),
        ]);
        MESSAGES.lock().unwrap().clear();
    }
}

#[test]
fn conversion_exposure_defers_child_frame_and_background_for_client_only_damage() {
    let mut user = User::new(80, 60);
    let parent_class = user.register_class(b"conversion parent", Class {
        procedure: User::def_window_proc,
    }).unwrap();
    let child_class = user.register_class(b"conversion child", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        match message.id {
            WM_NCCALCSIZE => {
                let mut client = user.non_client_calc_rect(window).unwrap();
                client.top += 1;
                user.set_non_client_calc_rect(window, client).unwrap();
                0
            }
            WM_NCPAINT | WM_ERASEBKGND => {
                let order = user.window_data(window).unwrap();
                let event = if message.id == WM_NCPAINT { 1 } else { 2 };
                user.set_window_data(window, order * 10 + event).unwrap();
                1
            }
            _ => user.def_window_proc(message),
        }
    }}).unwrap();
    let parent = user.create_window(WindowSpec {
        class: parent_class, parent: None,
        rect: Rect::new(0, 20, 40, 45), title: b"", visible: true,
    }).unwrap();
    let child = user.create_window(WindowSpec {
        class: child_class, parent: Some(parent),
        rect: Rect::new(0, 5, 30, 20), title: b"", visible: true,
    }).unwrap();
    user.set_convert_window_height(30).unwrap();
    let converter = user.create_convert_window(parent_class, 0).unwrap();
    user.show_convert_window(converter, 4).unwrap();

    let mut pixels = [0; 80 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let paint = user.begin_paint_dc(child, &mut gdi, display).unwrap();
    user.end_paint(&paint, &mut gdi).unwrap();
    user.set_window_data(child, 0).unwrap();
    user.set_convert_window_height_on_display(18, &mut gdi, display).unwrap();
    assert_eq!(user.window_data(child), Ok(0));
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(0, 4, 30, 14))));
    let paint = user.begin_paint_dc(child, &mut gdi, display).unwrap();
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(user.window_data(child), Ok(12));
}

#[test]
fn ncpaint_can_suppress_delegate_and_overlay_the_visible_frame() {
    const CUSTOM: ColorRef = ColorRef::rgb(120, 40, 30);
    fn custom(user: &User, window: WindowHandle, gdi: &mut Gdi<'_>, dc: dcpu32_gdi::DcHandle, paint: &Paint) -> Result<(), dcpu32_gdi::Error> {
        if user.window_data(window) == Ok(7) {
            return Err(dcpu32_gdi::Error::Aborted);
        }
        gdi.set_text_color(dc, CUSTOM)?;
        gdi.fill_solid_rect(dc, paint.rect, CUSTOM)
    }

    let mut user = User::new(64, 40);
    let class = user.register_class(b"frame paint", Class { procedure: |user, message| {
        if message.id != WM_NCPAINT {
            return user.def_window_proc(message);
        }
        assert_eq!((message.wparam, message.lparam), (0, 0));
        let window = message.window.unwrap();
        let mode = user.window_data(window).unwrap();
        if mode == 8 {
            user.destroy_window(window).unwrap();
            return 0;
        }
        if mode & 1 != 0 {
            user.def_window_proc(message);
        }
        if mode & 2 != 0 {
            user.set_non_client_paint(window, custom).unwrap();
        }
        0
    }}).unwrap();
    let owner = user.create_window_with_frame(WindowSpec {
        class, parent: None, rect: Rect::new(4, 4, 36, 26), title: b"", visible: true,
    }, WS_BORDER).unwrap();
    user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(17, 3, 26, 8), title: b"", visible: true,
    }).unwrap();
    assert_eq!(user.set_non_client_paint(owner, custom), Err(Error::InvalidParameter));

    let mut pixels = [ColorRef::WHITE.raw(); 64 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(64, 40, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let exposed = Point::new(5, 4);
    let covered = Point::new(18, 4);
    let client = Point::new(7, 7);

    user.paint(owner, &mut gdi, display, |_, _, _| Ok(())).unwrap();
    assert_eq!(gdi.get_pixel(display, exposed), Ok(ColorRef::WHITE));
    user.set_window_data(owner, 1).unwrap();
    user.send_message(owner, WM_NCPAINT, 0, 0).unwrap();
    let paint = user.begin_paint_dc(owner, &mut gdi, display).unwrap();
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(gdi.get_pixel(display, exposed), Ok(ColorRef::BLACK));

    let text_color = gdi.text_color(display).unwrap();
    user.set_window_data(owner, 7).unwrap();
    assert_eq!(user.draw_menu_bar(owner, &mut gdi, display), Err(Error::Graphics(dcpu32_gdi::Error::Aborted)));
    user.set_window_data(owner, 3).unwrap();
    user.paint(owner, &mut gdi, display, |_, _, _| Ok(())).unwrap();
    assert_eq!(gdi.get_pixel(display, exposed), Ok(CUSTOM));
    assert_eq!(gdi.get_pixel(display, covered), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, client), Ok(ColorRef::WHITE));
    assert_eq!(gdi.text_color(display), Ok(text_color));
    user.set_window_data(owner, 8).unwrap();
    user.draw_menu_bar(owner, &mut gdi, display).unwrap();
    assert!(!user.is_window(owner));
}

#[test]
fn get_update_rect_erases_the_visible_damage_once_after_a_successful_reply() {
    let mut user = User::new(30, 20);
    let class = user.register_class_with_dc_style(
        b"QueryErase", Class {
            procedure: |user, message| {
                if message.id == WM_ERASEBKGND {
                    let window = message.window.unwrap();
                    let count = user.window_data(window).unwrap() + 1;
                    user.set_window_data(window, count).unwrap();
                    if count == 1 {
                        return 0;
                    }
                }
                user.def_window_proc(message)
            },
        }, ClassDcStyle::Own,
    ).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(3, 5, 23, 15), title: b"", visible: true,
    }).unwrap();
    let mut pixels = [0; 600];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(30, 20, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.set_class_background_brush(class, Some(BrushHandle::WHITE), &gdi).unwrap();
    let dc = user.get_dc(Some(window), &mut gdi, display).unwrap();
    gdi.set_text_color(dc, ColorRef::rgb(20, 40, 60)).unwrap();
    assert!(user.release_dc(Some(window), dc, &mut gdi).unwrap());
    user.validate_rect(window, None).unwrap();
    assert_eq!(user.get_update_rect_with_erase(window, true, &mut gdi, display), Ok(None));

    user.invalidate_rect(window, Some(Rect::new(2, 1, 4, 3)), true).unwrap();
    user.invalidate_rect(window, Some(Rect::new(6, 1, 8, 3)), false).unwrap();
    let bounds = Some(Rect::new(2, 1, 8, 3));
    let sample = Point::new(5, 6);
    assert_eq!(user.get_update_rect_with_erase(window, false, &mut gdi, display), Ok(bounds));
    assert_eq!(user.window_data(window), Ok(0));
    assert_eq!(user.get_update_rect_with_erase(window, true, &mut gdi, display), Ok(bounds));
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::BLACK));
    assert_eq!(user.get_update_rect_with_erase(window, true, &mut gdi, display), Ok(bounds));
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, Point::new(7, 6)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(display, Point::new(9, 6)), Ok(ColorRef::WHITE));
    assert_eq!(user.get_update_rect_with_erase(window, true, &mut gdi, display), Ok(bounds));
    assert_eq!(user.window_data(window), Ok(2));
    assert_eq!(gdi.clip_box(dc).unwrap().1, Rect::new(0, 0, 20, 10));
    assert_eq!(gdi.text_color(dc), Ok(ColorRef::rgb(20, 40, 60)));
    let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    assert_eq!(Some(paint.rect), bounds);
    assert!(!paint.erase_background);
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(user.window_data(window), Ok(2));
    assert_eq!(user.get_update_rect(window), Ok(None));

    // The OEM region operation can validate the last damage while the
    // background erase flag remains set.
    let outside = Point::new(22, 14);
    gdi.set_pixel(display, outside, ColorRef::BLACK).unwrap();
    user.invalidate_rect(window, Some(Rect::new(2, 1, 4, 3)), true).unwrap();
    user.comp_update_rgn(window, None, UpdateOptions {
        validate: true, ..UpdateOptions::default()
    }).unwrap();
    assert_eq!(user.get_update_rect_with_erase(window, true, &mut gdi, display), Ok(None));
    assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::WHITE));
    assert_eq!(user.get_update_rect_with_erase(window, true, &mut gdi, display), Ok(None));
    assert_eq!(user.window_data(window), Ok(3));
}

#[test]
fn get_update_rect_releases_its_own_dc_if_the_erase_handler_destroys_the_window() {
    let mut user = User::new(12, 12);
    let class = user.register_class_with_dc_style(
        b"EraseQueryDestroys", Class {
            procedure: |user, message| {
                if message.id == WM_ERASEBKGND {
                    user.destroy_window(message.window.unwrap()).unwrap();
                    return 1;
                }
                user.def_window_proc(message)
            },
        }, ClassDcStyle::Own,
    ).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 8, 8), title: b"", visible: true,
    }).unwrap();
    let mut pixels = [0; 144];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(12, 12, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.invalidate_rect(window, None, true).unwrap();
    assert_eq!(
        user.get_update_rect_with_erase(window, true, &mut gdi, display),
        Err(Error::InvalidWindow),
    );
    assert_eq!(gdi.delete_dc(display), Ok(()));
}

#[test]
fn get_update_rect_preserves_the_dc_of_an_active_paint() {
    let mut user = User::new(12, 12);
    let class = user.register_class_with_dc_style(
        b"QueryWhilePainting", Class { procedure: User::def_window_proc }, ClassDcStyle::Own,
    ).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(1, 1, 9, 9), title: b"", visible: true,
    }).unwrap();
    let mut pixels = [0; 144];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(12, 12, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.set_class_background_brush(class, Some(BrushHandle::WHITE), &gdi).unwrap();
    let first = Rect::new(0, 0, 2, 2);
    let next = Rect::new(3, 3, 5, 5);
    user.validate_rect(window, None).unwrap();
    user.invalidate_rect(window, Some(first), false).unwrap();
    let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    user.invalidate_rect(window, Some(next), true).unwrap();
    assert_eq!(
        user.get_update_rect_with_erase(window, true, &mut gdi, display),
        Ok(Some(next)),
    );
    assert_eq!(gdi.clip_box(paint.dc()).unwrap().1, first);
    assert!(user.is_paint_active(&paint));
    assert_eq!(gdi.get_pixel(display, Point::new(4, 4)), Ok(ColorRef::WHITE));
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(user.get_update_rect(window), Ok(Some(next)));
}

#[test]
fn comp_update_rect_and_rgn_clip_the_same_area_at_different_points() {
    let mut user = User::new(80, 60);
    let class = user.register_class(b"Hierarchy", Class { procedure: User::def_window_proc }).unwrap();
    let window = |parent, rect, visible| WindowSpec { class, parent, rect, title: b"", visible };
    let root = user.create_window(window(None, Rect::new(10, 10, 30, 30), true)).unwrap();
    let child = user.create_window(window(Some(root), Rect::new(15, 4, 32, 14), true)).unwrap();
    let grandchild =
        user.create_window(window(Some(child), Rect::new(2, 1, 16, 7), true)).unwrap();
    let hidden = user.create_window(window(Some(root), Rect::new(17, 4, 29, 14), false)).unwrap();
    let hidden_child =
        user.create_window(window(Some(hidden), Rect::new(0, 0, 10, 10), true)).unwrap();
    let windows = [root, child, grandchild, hidden, hidden_child];
    for window in windows {
        user.validate_rect(window, None).unwrap();
    }

    let request = Rect::new(18, 5, 27, 9);
    let options = UpdateOptions { children: true, ..UpdateOptions::default() };
    user.comp_update_rect(Some(root), Some(request), options).unwrap();
    assert_eq!(user.get_update_rect(root), Ok(Some(Rect::new(18, 5, 20, 9))));
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(3, 1, 5, 5))));
    assert_eq!(user.get_update_rect(grandchild), Ok(Some(Rect::new(1, 0, 3, 4))));
    assert_eq!(user.get_update_rect(hidden), Ok(None));
    assert_eq!(user.get_update_rect(hidden_child), Ok(None));

    let validate = UpdateOptions { validate: true, ..options };
    user.validate_rgn_oem(root, None).unwrap();
    let region = Region::rectangle(request);
    user.invalidate_rgn_oem(root, Some(&region), false).unwrap();
    assert_eq!(user.get_update_rect(root), Ok(Some(Rect::new(18, 5, 20, 9))));
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(3, 1, 12, 5))));
    assert_eq!(user.get_update_rect(grandchild), Ok(Some(Rect::new(1, 0, 10, 4))));
    assert_eq!(region.bounds(), request);
    let cut = Rect::new(17, 4, 29, 7);
    user.comp_update_rect(Some(root), Some(cut), validate).unwrap();
    assert_eq!(user.get_update_rect(root), Ok(Some(Rect::new(18, 7, 20, 9))));
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(3, 1, 12, 5))));
    user.validate_rgn_oem(root, Some(&Region::rectangle(cut))).unwrap();
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(3, 3, 12, 5))));
    assert_eq!(user.get_update_rect(grandchild), Ok(Some(Rect::new(1, 2, 10, 4))));
    user.validate_rgn_oem(root, None).unwrap();
    for window in windows {
        assert_eq!(user.get_update_rect(window), Ok(None));
    }
}

#[test]
fn oem_rect_updates_clip_to_the_frame_and_refresh_the_display_without_a_window() {
    let mut user = User::new(60, 40);
    let class = user.register_class(b"OEM rectangle updates", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        if message.id == WM_NCPAINT {
            let count = user.window_data(window).unwrap();
            user.set_window_data(window, count + 1).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let root = user.create_window_with_frame(WindowSpec {
        class, parent: None, rect: Rect::new(10, 10, 40, 30), title: b"", visible: true,
    }, WS_BORDER).unwrap();
    let child = user.create_window(WindowSpec {
        class, parent: Some(root), rect: Rect::new(-3, 4, 7, 10), title: b"", visible: true,
    }).unwrap();
    user.validate_rect(root, None).unwrap();
    user.validate_rect(child, None).unwrap();

    let mut pixels = [0; 60 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(60, 40, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let rect = Rect::new(-3, 4, 0, 6);
    user.invalidate_rect_oem(Some(root), Some(rect), false, &mut gdi, dc).unwrap();
    assert_eq!(user.get_update_rect(root), Ok(None));
    assert_eq!(user.get_update_rect(child), Ok(Some(Rect::new(2, 0, 3, 2))));
    user.validate_rect_oem(Some(root), Some(rect), &mut gdi, dc).unwrap();
    assert_eq!(user.get_update_rect(child), Ok(None));

    let point = Point::new(2, 2);
    let background = user.get_sys_color(COLOR_BACKGROUND);
    let marker = ColorRef::rgb(9, 64, 123);
    for validate in [false, true] {
        user.set_window_data(root, 0).unwrap();
        gdi.set_pixel(dc, point, marker).unwrap();
        if validate {
            user.validate_rect_oem(None, Some(rect), &mut gdi, dc).unwrap();
        } else {
            user.invalidate_rect_oem(None, Some(rect), false, &mut gdi, dc).unwrap();
        }
        assert_eq!(gdi.get_pixel(dc, point), Ok(background));
        assert_eq!(user.window_data(root), Ok(1));
        assert_eq!(user.get_update_rect(root), Ok(Some(user.get_client_rect(root).unwrap())));
        assert_eq!(user.get_update_rect(child), Ok(Some(user.get_client_rect(child).unwrap())));
        assert!(user.take_display_redraw());
    }
}

#[test]
fn comp_update_rgn_marks_child_frames_and_replaces_erase_on_whole_invalidation() {
    let mut user = User::new(40, 30);
    let class = user.register_class(b"UpdateFrame", Class { procedure: User::def_window_proc }).unwrap();
    let root = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(2, 2, 36, 28), title: b"", visible: true,
    }).unwrap();
    let child = user.create_window_with_frame(WindowSpec {
        class, parent: Some(root), rect: Rect::new(3, 3, 28, 22), title: b"", visible: true,
    }, WS_BORDER).unwrap();
    for window in [root, child] {
        user.send_message(window, WM_PAINT, 0, 0).unwrap();
    }
    user.invalidate_rgn_oem(root, None, true).unwrap();
    assert!(user.begin_paint(child).unwrap().erase_background);
    assert!(user.peek_message(MessageFilter {
        window: Some(child), range: Some((WM_PAINT, WM_PAINT)),
    }, false).is_some());
    user.invalidate_rgn_oem(root, None, false).unwrap();
    assert!(!user.begin_paint(root).unwrap().erase_background);
    assert!(!user.begin_paint(child).unwrap().erase_background);
}

#[test]
fn comp_update_rgn_accepts_the_minimum_i32_client_origin() {
    let mut user = User::new(40, 30);
    let class = user
        .register_class(b"NegativeOrigin", Class { procedure: User::def_window_proc })
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(i32::MIN, 0, i32::MIN + 30, 20),
            title: b"",
            visible: true,
        })
        .unwrap();
    user.validate_rect(window, None).unwrap();
    let rect = Rect::new(0, 3, 5, 6);
    user.comp_update_rgn(window, Some(&Region::rectangle(rect)), UpdateOptions::default())
        .unwrap();
    assert_eq!(user.get_update_rect(window), Ok(Some(rect)));
}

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
        user.release_dc(None, dc, &mut gdi),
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
fn icon_background_erase_resets_the_target_brush_origin_before_the_window_procedure() {
    let mut user = User::new(120, 80);
    let class = user.register_class_with_dc_style(
        b"Icon erase", Class { procedure: User::def_window_proc }, ClassDcStyle::Own,
    ).unwrap();
    let window = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(15, 5, 65, 40),
        title: b"",
        visible: true,
    }).unwrap();
    user.close_window(window).unwrap();
    user.set_window_procedure_on_display(window, Some(|user, message, gdi, display| {
        if message.id == WM_ERASEBKGND && user.is_iconic(message.window.unwrap()) {
            let dc = gdi.dc_from_raw(message.wparam).unwrap();
            assert_ne!(dc, display);
            assert_eq!(gdi.brush_origin(dc), Ok(Point::default()));
        }
        user.def_window_proc_on_display(message, gdi, display)
    })).unwrap();
    let mut pixels = vec![0; 120 * 80];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 80, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let display_origin = Point::new(7, 2);
    let old_origin = Point::new(4, 3);
    gdi.set_brush_origin(display, display_origin).unwrap();
    user.set_class_background_brush(class, Some(BrushHandle::WHITE), &gdi).unwrap();
    let dc = user.get_dc(Some(window), &mut gdi, display).unwrap();
    user.release_dc(Some(window), dc, &mut gdi).unwrap();

    gdi.set_brush_origin(dc, old_origin).unwrap();
    let erase = Message::window(window, WM_ERASEBKGND, dc.raw(), 0);
    user.dispatch_message_on_display(erase, &mut gdi, display).unwrap();
    assert_eq!(gdi.brush_origin(dc), Ok(Point::default()));
    assert_eq!(gdi.brush_origin(display), Ok(display_origin));

    gdi.set_brush_origin(dc, old_origin).unwrap();
    let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    assert_eq!(paint.dc(), dc);
    assert!(!paint.erase_background);
    assert_eq!(gdi.brush_origin(dc), Ok(Point::default()));
    user.end_paint(&paint, &mut gdi).unwrap();

    gdi.set_brush_origin(dc, old_origin).unwrap();
    user.invalidate_rect(window, None, true).unwrap();
    assert!(user.get_update_rect_with_erase(window, true, &mut gdi, display).unwrap().is_some());
    assert_eq!(gdi.brush_origin(dc), Ok(Point::default()));

    user.open_icon(window).unwrap();
    gdi.set_brush_origin(dc, old_origin).unwrap();
    let paint = user.begin_paint_dc(window, &mut gdi, display).unwrap();
    assert_eq!(gdi.brush_origin(paint.dc()), Ok(old_origin));
    assert_eq!(gdi.brush_origin(display), Ok(display_origin));
    user.end_paint(&paint, &mut gdi).unwrap();
}

#[test]
fn explicit_default_background_erase_fills_the_passed_dc_and_reports_success() {
    let mut user = User::new(16, 16);
    let selector = (COLOR_INACTIVECAPTION + 1) as u32;
    let class = user.register_class_fields(
        dcpu32_win_user::ClassSelector::Name(b"Erase"),
        Class { procedure: User::def_window_proc },
        dcpu32_win_user::ClassRegistration { background: selector, ..Default::default() },
    ).unwrap();
    let window = user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(2, 3, 10, 11),
        title: b"",
        visible: true,
    }).unwrap();
    user.set_window_procedure_on_display(window, Some(User::def_window_proc_on_display)).unwrap();
    let mut pixels = [0; 16 * 16];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(16, 16, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let dc = user.get_dc(Some(window), &mut gdi, display).unwrap();
    gdi.intersect_clip_rect(dc, Rect::new(1, 1, 3, 3)).unwrap();
    let erase = Message::window(window, WM_ERASEBKGND, dc.raw(), 0);
    let initial = ColorRef::rgb(7, 11, 13);
    user.set_sys_colors(&[(COLOR_INACTIVECAPTION, initial)]).unwrap();
    assert_eq!(user.dispatch_message_on_display(erase, &mut gdi, display), Ok(1));
    assert_eq!(gdi.get_pixel(display, Point::new(3, 4)), Ok(initial));
    assert_eq!(user.set_class_word(window, GCW_HBRBACKGROUND, 0), Ok(selector));
    assert_eq!(user.dispatch_message_on_display(erase, &mut gdi, display), Ok(0));
    assert_eq!(gdi.get_pixel(display, Point::new(3, 4)), Ok(initial));
    user.set_class_background_brush(class, Some(BrushHandle::WHITE), &gdi).unwrap();
    assert_eq!(user.dispatch_message_on_display(erase, &mut gdi, display), Ok(1));
    assert_eq!(gdi.get_pixel(display, Point::new(3, 4)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, Point::new(2, 3)), Ok(ColorRef::BLACK));
    assert_eq!(user.dispatch_message_on_display(Message { wparam: 0, ..erase }, &mut gdi, display), Ok(0));

    assert_eq!(selector, BrushHandle::WHITE.raw());
    assert_eq!(user.set_class_word(window, GCW_HBRBACKGROUND, selector), Ok(selector));
    for color in [ColorRef::rgb(20, 40, 60), ColorRef::rgb(63, 90, 120)] {
        user.set_sys_colors(&[(COLOR_INACTIVECAPTION, color)]).unwrap();
        assert_eq!(user.get_class_word(window, GCW_HBRBACKGROUND), Ok(selector));
        assert_eq!(user.dispatch_message_on_display(erase, &mut gdi, display), Ok(1));
        assert_eq!(gdi.get_pixel(display, Point::new(3, 4)), Ok(color));
    }
    let brush = gdi.create_solid_brush(ColorRef::BLACK).unwrap();
    assert!(brush.raw() > 10);
    assert_eq!(user.set_class_word(window, GCW_HBRBACKGROUND, brush.raw()), Ok(selector));
    assert_eq!(user.dispatch_message_on_display(erase, &mut gdi, display), Ok(1));
    assert_eq!(gdi.get_pixel(display, Point::new(3, 4)), Ok(ColorRef::BLACK));
    assert_eq!(user.set_class_word(window, GCW_HBRBACKGROUND, 0), Ok(brush.raw()));
    assert_eq!(user.dispatch_message_on_display(erase, &mut gdi, display), Ok(0));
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

#[test]
fn paint_queue_visits_the_front_child_subtree_before_its_back_sibling() {
    let mut user = User::new(120, 80);
    let class = user.register_class(b"Paint order", Class { procedure: User::def_window_proc }).unwrap();
    let mut create = |parent, rect| user.create_window(WindowSpec {
        class, parent, rect, title: b"", visible: true,
    }).unwrap();
    let root = create(None, Rect::new(0, 0, 100, 70));
    let back = create(Some(root), Rect::new(2, 2, 20, 20));
    let front = create(Some(root), Rect::new(30, 2, 60, 30));
    let nested = create(Some(front), Rect::new(1, 1, 10, 10));
    let filter = MessageFilter { window: Some(root), range: Some((WM_PAINT, WM_PAINT)) };
    for expected in [root, front, nested, back] {
        assert_eq!(user.peek_message(filter, true).unwrap().window, Some(expected));
        user.validate_rect(expected, None).unwrap();
    }
    assert!(user.peek_message(filter, false).is_none());
}
