use dcpu32_win_user::*;

fn create_hidden(user: &mut User, class: ClassHandle) -> WindowHandle {
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 1, 1),
        title: b"",
        visible: false,
    })
    .unwrap()
}

fn open(user: &mut User, class: ClassHandle, column: TileColumn) -> WindowHandle {
    let window = create_hidden(user, class);
    assert_eq!(
        user.show_window_mode(window, ShowWindowMode::Column(column)),
        Ok(false)
    );
    window
}

fn tile_input(user: &mut User, id: u32) {
    let event = user
        .peek_message(
            MessageFilter {
                window: None,
                range: Some((id, id)),
            },
            true,
        )
        .unwrap();
    user.dispatch_message(event).unwrap();
}

fn tile_key(user: &mut User, key: u32) {
    user.post_key(key, true).unwrap();
    tile_input(user, WM_KEYDOWN);
}

fn tile_mouse(user: &mut User, id: u32, point: Point) {
    user.post_mouse(id, point, 0).unwrap();
    tile_input(user, id);
}

#[test]
fn writing_visibility_reflows_tiles_without_show_window_messages() {
    const VISIBLE: u32 = 0x1000_0000;
    let mut user = User::new(640, 300);
    let class = user.register_class(b"Visibility", Class { procedure: |user, message| {
        if message.id == WM_SHOWWINDOW {
            let window = message.window.unwrap();
            user.set_window_data(window, user.window_data(window).unwrap() + 1).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let target = open(&mut user, class, TileColumn::Rightmost);
    let peer = open(&mut user, class, TileColumn::NewRightmost);
    let peer_before = user.get_window_rect(peer).unwrap();
    let style = user.get_window_long(target, GWL_STYLE).unwrap();
    let messages = user.window_data(target).unwrap();
    let hidden = (style & !VISIBLE) | WS_BORDER;
    assert_eq!(user.set_window_long(target, GWL_STYLE, hidden), Ok(style));
    assert_eq!(user.get_window_long(target, GWL_STYLE), Ok(hidden));
    assert!(!user.is_window_visible(target));
    assert_ne!(user.get_window_rect(peer), Ok(peer_before));
    let shown = (hidden | VISIBLE) & !WS_BORDER;
    assert_eq!(user.set_window_long(target, GWL_STYLE, shown), Ok(hidden));
    assert_eq!(user.get_window_long(target, GWL_STYLE), Ok(shown));
    assert!(user.is_window_visible(target));
    let target_bounds = user.get_window_rect(target).unwrap();
    let peer_bounds = user.get_window_rect(peer).unwrap();
    assert!(target_bounds.intersection(peer_bounds).is_empty());
    assert_eq!(user.window_data(target), Ok(messages));
}

#[test]
fn changing_a_tile_to_a_child_rebases_against_its_parents_new_tile() {
    let mut user = User::new(640, 300);
    let class = user.register_class(b"Role and tile", Class { procedure: User::def_window_proc }).unwrap();
    let owner = create_hidden(&mut user, class);
    let child = user.create_window(WindowSpec {
        class, parent: Some(owner), rect: Rect::new(2, 4, 20, 19), title: b"", visible: false,
    }).unwrap();
    let style = user.get_window_long(child, GWL_STYLE).unwrap();
    user.set_window_long(child, GWL_STYLE, style & !WS_CHILD).unwrap();
    user.show_window_mode(child, ShowWindowMode::Column(TileColumn::Rightmost)).unwrap();
    user.show_window_mode(owner, ShowWindowMode::Column(TileColumn::NewRightmost)).unwrap();
    let bounds = user.get_window_rect(child).unwrap();
    let owner_bounds = user.get_window_rect(owner).unwrap();
    assert!(bounds.left < owner_bounds.left);
    let style = user.get_window_long(child, GWL_STYLE).unwrap();
    assert_eq!(user.set_window_long(child, GWL_STYLE, style | WS_CHILD), Ok(style));
    assert!(user.is_child(owner, child));
    assert_ne!(user.get_window_rect(owner), Ok(owner_bounds));
    assert_eq!(user.get_window_rect(child), Ok(bounds));
}

#[test]
fn writing_iconic_style_preserves_geometry_and_ordinary_minimize_and_restore() {
    let mut user = User::new(640, 300);
    let class = user.register_class(b"Iconic style", Class { procedure: |user, message| {
        if matches!(message.id, WM_SHOWWINDOW | WM_MOVE | WM_SIZE) {
            let window = message.window.unwrap();
            user.set_window_data(window, user.window_data(window).unwrap() + 1).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let target = open(&mut user, class, TileColumn::Rightmost);
    let peer = open(&mut user, class, TileColumn::NewRightmost);
    let windows = |user: &User| (user.get_window_rect(target), user.get_window_rect(peer));
    let initial = windows(&user);
    let client = user.get_client_rect(target);
    let notifications = user.window_data(target);
    let style = user.get_window_long(target, GWL_STYLE).unwrap();

    assert_eq!(user.set_window_long(target, GWL_STYLE, style | WS_ICONIC), Ok(style));
    assert!(user.is_iconic(target));
    assert!(!user.is_window_visible(target));
    assert_eq!(user.get_window_long(target, GWL_STYLE), Ok(style | WS_ICONIC));
    assert_eq!(windows(&user), initial);
    assert_eq!(user.get_client_rect(target), client);
    assert_eq!(user.window_data(target), notifications);
    assert_eq!(user.set_window_long(target, GWL_STYLE, style), Ok(style | WS_ICONIC));
    assert!(!user.is_iconic(target));
    assert!(user.is_window_visible(target));
    assert_eq!(windows(&user), initial);
    assert_eq!(user.window_data(target), notifications);

    user.show_window_mode(target, ShowWindowMode::Icon).unwrap();
    assert!(user.is_iconic(target));
    assert_ne!(windows(&user), initial);
    let icon_placement = windows(&user);
    let notifications = user.window_data(target);
    let style = user.get_window_long(target, GWL_STYLE).unwrap();
    assert_ne!(style & WS_ICONIC, 0);
    assert_eq!(user.set_window_long(target, GWL_STYLE, style & !WS_ICONIC), Ok(style));
    assert!(!user.is_iconic(target));
    assert!(user.is_window_visible(target));
    assert_eq!(windows(&user), icon_placement);
    assert_eq!(user.window_data(target), notifications);
    assert_eq!(user.set_window_long(target, GWL_STYLE, style), Ok(style & !WS_ICONIC));
    assert!(user.is_iconic(target));
    assert_eq!(user.open_icon(target), Ok(true));
    assert!(!user.is_iconic(target));
    assert_eq!(user.get_window_long(target, GWL_STYLE).unwrap() & WS_ICONIC, 0);
    assert_ne!(windows(&user), icon_placement);
}

#[test]
fn popup_visibility_keeps_the_front_popup_dc_and_replaces_visibility_for_lower_targets() {
    use dcpu32_gdi::{ColorRef, Gdi};
    let mut user = User::new(120, 100);
    let class = user.register_class(b"Cover", Class { procedure: User::def_window_proc }).unwrap();
    let mut pixels = [ColorRef::WHITE.raw(); 120 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let initial = Rect::new(2, 2, 8, 8);
    gdi.intersect_vis_rect(dc, initial).unwrap();
    user.select_popup_visibility(&mut gdi, dc, None).unwrap();
    assert_eq!(gdi.clip_box(dc).unwrap().1, initial);
    let mut popup = |left, visible| user.create_popup_window(WindowSpec {
        class, parent: None, rect: Rect::new(left, 12, left + 10, 30), title: b"", visible,
    }, None).unwrap();
    let back = popup(20, true);
    let _hidden = popup(40, false);
    let front = popup(60, true);
    user.select_popup_visibility(&mut gdi, dc, Some(front)).unwrap();
    assert_eq!(gdi.clip_box(dc).unwrap().1, initial);
    user.select_popup_visibility(&mut gdi, dc, Some(back)).unwrap();
    assert!(gdi.get_pixel(dc, Point::new(65, 20)).is_err());
    assert_eq!(gdi.get_pixel(dc, Point::new(25, 20)), Ok(ColorRef::WHITE));
    user.select_popup_visibility(&mut gdi, dc, None).unwrap();
    assert!(gdi.get_pixel(dc, Point::new(25, 20)).is_err());
    assert_eq!(gdi.get_pixel(dc, Point::new(45, 20)), Ok(ColorRef::WHITE));
    gdi.select_vis_rgn(dc, None).unwrap();
    user.set_sys_colors(&[(COLOR_BACKGROUND, ColorRef::BLACK)]).unwrap();
    user.erase_tiled_background(Rect::new(0, 0, 80, 90), &mut gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(25, 20)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(65, 20)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(45, 80)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(82, 80)), Ok(ColorRef::WHITE));
}

#[test]
fn tiled_background_clips_to_request_and_work_area_and_erases_the_last_tile_immediately() {
    use dcpu32_gdi::{ColorRef, Gdi};
    let mut user = User::new(120, 100);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let cover = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(8, 8, 16, 16), title: b"", visible: true,
    }).unwrap();
    let background = ColorRef::rgb(40, 100, 160);
    user.set_sys_colors(&[(COLOR_BACKGROUND, background)]).unwrap();
    let mut pixels = [ColorRef::WHITE.raw(); 120 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 100, &mut pixels).unwrap();
    let display = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(display, bitmap).unwrap();
    user.erase_tiled_background(Rect::new(4, 4, 32, 90), &mut gdi, display).unwrap();
    for (point, expected) in [
        (Point::new(4, 4), background), (Point::new(31, 71), background),
        (Point::new(8, 8), ColorRef::WHITE), (Point::new(32, 10), ColorRef::WHITE),
        (Point::new(5, 72), ColorRef::WHITE),
    ] {
        assert_eq!(gdi.get_pixel(display, point), Ok(expected));
    }
    user.destroy_window(cover).unwrap();
    let tile = open(&mut user, class, TileColumn::Rightmost);
    let sample = Point::new(65, 20);
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::WHITE));
    assert_eq!(user.close_window_on_display(tile, &mut gdi, display), Ok(true));
    assert_eq!(gdi.get_pixel(display, sample), Ok(background));
}

#[test]
fn closing_the_last_tile_clears_the_visible_work_area_immediately() {
    use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi};

    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let tile = open(&mut user, class, TileColumn::Rightmost);
    let overlay = |rect| WindowSpec { class, parent: None, rect, title: b"", visible: true };
    user.create_window(overlay(Rect::new(12, 12, 40, 40))).unwrap();
    user.create_popup_window(overlay(Rect::new(48, 12, 80, 40)), None).unwrap();

    let mut pixels = [ColorRef::WHITE.raw(); 240 * 150];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(240, 150, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let background = ColorRef::rgb(40, 100, 160);
    user.set_sys_colors(&[(COLOR_BACKGROUND, background)]).unwrap();

    user.destroy_window_on_display(tile, &mut gdi, display).unwrap();
    assert!(!user.is_window(tile));
    for (point, expected) in [
        (Point::new(5, 5), background),
        (Point::new(130, 110), background),
        (Point::new(20, 20), ColorRef::WHITE),
        (Point::new(60, 20), ColorRef::WHITE),
        (Point::new(130, 130), ColorRef::WHITE),
    ] {
        assert_eq!(gdi.get_pixel(display, point), Ok(expected), "{point:?}");
    }
}

#[test]
fn closing_a_tile_on_display_preserves_clean_pixels_of_the_survivor() {
    for dispatch in [true, false] {
        assert_tile_removal_preserves_clean_pixels(dispatch);
    }
}

fn assert_tile_removal_preserves_clean_pixels(dispatch: bool) {
    use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi, Rop3};

    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let removed = open(&mut user, class, TileColumn::Rightmost);
    let survivor = open(&mut user, class, TileColumn::NewRightmost);
    let clean = Point::new(8, 6);
    let covered = Point::new(4, 6);
    let old_clean = user.client_to_screen(survivor, clean).unwrap();
    let old_covered = user.client_to_screen(survivor, covered).unwrap();
    user.create_popup_window(WindowSpec {
        class, parent: None,
        rect: Rect::new(old_covered.x, old_covered.y, old_covered.x + 1, old_covered.y + 1),
        title: b"", visible: true,
    }, None).unwrap();

    let mut pixels = [ColorRef::WHITE.raw(); 240 * 150];
    let mut scratch = [0; 240 * 150];
    let mut gdi = Gdi::new();
    gdi.replace_snapshot_workspace(Some(&mut scratch));
    let bitmap = gdi.create_bitmap(240, 150, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let red = ColorRef::rgb(190, 0, 0);
    let blue = ColorRef::rgb(0, 0, 190);
    gdi.set_pixel(display, old_clean, red).unwrap();
    gdi.set_pixel(display, old_covered, blue).unwrap();
    user.validate_rect(survivor, None).unwrap();

    if dispatch {
        user.set_window_procedure_on_display(removed, Some(User::def_window_proc_on_display)).unwrap();
        user.dispatch_message_on_display(Message::window(removed, WM_CLOSE, 0, 0), &mut gdi, display).unwrap();
    } else {
        user.destroy_window_on_display(removed, &mut gdi, display).unwrap();
    }
    assert!(!user.is_window(removed));
    assert_eq!(user.client_to_screen(survivor, clean), Ok(clean));
    assert_eq!(gdi.get_pixel(display, clean), Ok(red));
    assert_eq!(gdi.get_pixel(display, covered), Ok(ColorRef::WHITE));

    let paint = user.begin_paint_dc(survivor, &mut gdi, display).unwrap();
    gdi.pat_blt(paint.dc(), Rect::new(0, 0, 240, 122), Rop3::BLACKNESS).unwrap();
    user.end_paint(&paint, &mut gdi).unwrap();
    assert_eq!(gdi.get_pixel(display, clean), Ok(red));
    assert_eq!(gdi.get_pixel(display, covered), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(display, Point::new(190, 6)), Ok(ColorRef::BLACK));
}

#[test]
fn destroying_an_icon_preserves_pixels_during_the_column_refit() {
    use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi};

    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let icon = create_hidden(&mut user, class);
    user.show_window_mode(icon, ShowWindowMode::IconSlot(3)).unwrap();
    user.set_window_procedure_on_display(icon, Some(User::def_window_proc_on_display)).unwrap();
    open(&mut user, class, TileColumn::Rightmost);
    let lower = open(&mut user, class, TileColumn::Rightmost);
    let sample = Point::new(8, 6);
    let original = user.client_to_screen(lower, sample).unwrap();

    let mut pixels = [ColorRef::WHITE.raw(); 240 * 150];
    let mut scratch = [0; 240 * 150];
    let mut gdi = Gdi::new();
    gdi.replace_snapshot_workspace(Some(&mut scratch));
    let bitmap = gdi.create_bitmap(240, 150, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let red = ColorRef::rgb(190, 0, 0);
    gdi.set_pixel(display, original, red).unwrap();
    user.validate_rect(lower, None).unwrap();

    user.dispatch_message_on_display(Message::window(icon, WM_CLOSE, 0, 0), &mut gdi, display).unwrap();
    assert!(!user.is_window(icon));
    assert_eq!(user.icon_band_height(), 28);
    let destination = user.client_to_screen(lower, sample).unwrap();
    assert!(destination.y > original.y);
    assert_eq!(gdi.get_pixel(display, destination), Ok(red));
}

#[test]
fn destroying_a_fullscreen_window_clears_the_exposed_desktop_with_tiles_remaining() {
    use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi};

    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let tile = open(&mut user, class, TileColumn::Rightmost);
    let fullscreen = create_hidden(&mut user, class);
    user.show_window_mode(fullscreen, ShowWindowMode::Fullscreen).unwrap();
    assert!(user.is_fullscreen(fullscreen));
    user.create_popup_window(WindowSpec {
        class, parent: None, rect: Rect::new(12, 125, 40, 145), title: b"", visible: true,
    }, None).unwrap();

    let mut pixels = [ColorRef::WHITE.raw(); 240 * 150];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(240, 150, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let background = ColorRef::rgb(40, 100, 160);
    user.set_sys_colors(&[(COLOR_BACKGROUND, background)]).unwrap();

    user.dispatch_message_on_display(Message::window(fullscreen, WM_CLOSE, 0, 0), &mut gdi, display).unwrap();
    assert!(!user.is_window(fullscreen));
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 0, 240, 122)));
    assert_eq!(gdi.get_pixel(display, Point::new(130, 130)), Ok(background));
    assert_eq!(gdi.get_pixel(display, Point::new(20, 130)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, Point::new(130, 20)), Ok(ColorRef::WHITE));
}

#[test]
fn destroying_fullscreen_owner_applies_a_band_shrink_deferred_while_covered() {
    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: |user, message| {
        if message.id == WM_SIZE && message.wparam == SIZEZOOMSHOW {
            let survivor = message.window.unwrap();
            assert_eq!(user.get_window_rect(survivor).unwrap().bottom, 122);
            user.set_window_data(survivor, 1).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let icon = create_hidden(&mut user, class);
    user.show_window_mode(icon, ShowWindowMode::IconSlot(3)).unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let fullscreen = create_hidden(&mut user, class);
    user.show_window_mode(fullscreen, ShowWindowMode::Fullscreen).unwrap();
    assert!(user.is_fullscreen(fullscreen));

    user.destroy_window(icon).unwrap();
    assert_eq!(user.icon_band_height(), 28);
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 120, 94)));
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(120, 0, 240, 94)));

    user.destroy_window(fullscreen).unwrap();
    assert_eq!(user.icon_band_height(), 28);
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 120, 122)));
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(120, 0, 240, 122)));
    assert_eq!(user.window_data(left), Ok(1));
    assert_eq!(user.window_data(right), Ok(1));
}

#[test]
fn leaving_fullscreen_applies_deferred_column_heights_before_notifications() {
    let mut user = User::new(240, 150);
    let class = user.register_class(b"Restore tiling", Class { procedure: |user, message| {
        if message.id == WM_SIZE {
            let window = message.window.unwrap();
            let count = user.window_data(window).unwrap();
            if count != 0 && matches!(message.wparam, SIZENORMAL | SIZEZOOMSHOW) {
                for column in 0..2 {
                    let tile = user.previous_tiled_window(column, None).unwrap();
                    assert_eq!(user.get_window_rect(tile).unwrap().bottom, 122);
                }
                user.set_window_data(window, count + 1).unwrap();
            }
        }
        user.def_window_proc(message)
    }}).unwrap();
    let icon = create_hidden(&mut user, class);
    user.show_window_mode(icon, ShowWindowMode::IconSlot(3)).unwrap();
    let fullscreen = open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    user.show_window_mode(fullscreen, ShowWindowMode::Fullscreen).unwrap();
    user.destroy_window(icon).unwrap();
    assert_eq!(user.get_window_rect(right).unwrap().bottom, 94);
    user.set_window_data(fullscreen, 1).unwrap();

    user.send_message(fullscreen, WM_SYSCOMMAND, SC_ZOOM, 0).unwrap();
    assert!(!user.is_fullscreen(fullscreen));
    assert_eq!(user.get_window_rect(fullscreen), Ok(Rect::new(0, 0, 120, 122)));
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(120, 0, 240, 122)));
    assert_eq!(user.window_data(fullscreen), Ok(2));
}

#[test]
fn leaving_fullscreen_restores_saved_tiles_when_the_work_area_cannot_fit_them() {
    let mut user = User::new(240, 57);
    let class = user.register_class(b"Restore tiling", Class { procedure: User::def_window_proc }).unwrap();
    let fullscreen = open(&mut user, class, TileColumn::Rightmost);
    let lower = open(&mut user, class, TileColumn::Rightmost);
    let saved = user.get_window_rect(fullscreen).unwrap();
    let saved_lower = user.get_window_rect(lower).unwrap();

    user.show_window_mode(fullscreen, ShowWindowMode::Fullscreen).unwrap();
    let icon = create_hidden(&mut user, class);
    user.show_window_mode(icon, ShowWindowMode::IconSlot(3)).unwrap();
    assert_eq!(user.icon_band_height(), 56);
    assert!(user.is_fullscreen(fullscreen));

    user.send_message(fullscreen, WM_SYSCOMMAND, SC_ZOOM, 0).unwrap();
    assert!(!user.is_fullscreen(fullscreen));
    assert_eq!(user.get_window_rect(fullscreen), Ok(saved));
    assert_eq!(user.get_window_rect(lower), Ok(saved_lower));
    assert!(user.is_iconic(icon));
}

#[test]
fn find_window_selects_the_first_matching_tile() {
    let mut user = User::new(480, 320);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    open(&mut user, class, TileColumn::NewRightmost);
    assert_eq!(user.find_window(Some(b"Tile"), Some(b"")), Some(left));
}

#[test]
fn previous_tiled_window_walks_one_column_in_screen_order() {
    let mut user = User::new(480, 320);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    assert_eq!(user.previous_tiled_window(0, None), None);
    let first = open(&mut user, class, TileColumn::Rightmost);
    let second = open(&mut user, class, TileColumn::Rightmost);
    let third = open(&mut user, class, TileColumn::Rightmost);
    let other = open(&mut user, class, TileColumn::NewRightmost);
    assert_eq!(user.previous_tiled_window(0, Some(first)), None);
    assert_eq!(user.previous_tiled_window(0, Some(second)), Some(first));
    assert_eq!(user.previous_tiled_window(0, Some(third)), Some(second));
    assert_eq!(user.previous_tiled_window(0, Some(other)), Some(third));
    assert_eq!(user.previous_tiled_window(0, None), Some(third));
    assert_eq!(user.previous_tiled_window(1, None), Some(other));
    assert_eq!(user.previous_tiled_window(2, None), None);
    user.destroy_window(second).unwrap();
    assert_eq!(user.previous_tiled_window(0, Some(third)), Some(first));
}

#[test]
fn user_mul_div_preserves_the_oem_bias_and_widens_the_product() {
    use dcpu32_win_user::{mul_div, Error};

    assert_eq!(mul_div(1, 3, 2), Ok(2));
    assert_eq!(mul_div(-1, 3, 2), Ok(-1));
    assert_eq!(mul_div(1, 3, -2), Ok(-1_073_741_825));
    assert_eq!(mul_div(i32::MIN, i32::MAX, 0), Ok(i32::MIN));
    assert_eq!(mul_div(100_000, 100_000, 2_000), Ok(5_000_000));
    assert_eq!(mul_div(i32::MAX, 2, 1), Err(Error::InvalidParameter));
}

#[test]
fn icon_band_resize_survives_a_round_trip_until_consumed() {
    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let window = create_hidden(&mut user, class);
    let bottom_row = Point::new(80, 122);
    assert_eq!(user.icon_band_height(), 28);
    assert_eq!(user.icon_slot_at_point(bottom_row), Some(1));
    assert!(!user.take_icon_band_resize());
    user.show_window_mode(window, ShowWindowMode::IconSlot(0)).unwrap();
    assert!(!user.take_icon_band_resize());
    user.show_window_mode(window, ShowWindowMode::IconSlot(1)).unwrap();
    assert!(!user.take_icon_band_resize());
    user.show_window_mode(window, ShowWindowMode::IconSlot(3)).unwrap();
    user.show_window_mode(window, ShowWindowMode::IconSlot(0)).unwrap();
    assert_eq!(user.icon_band_height(), 28);
    assert!(user.take_icon_band_resize());
    assert!(!user.take_icon_band_resize());
    user.destroy_window(window).unwrap();
    assert_eq!(user.icon_band_height(), 0);
    assert_eq!(user.icon_slot_at_point(bottom_row), None);
    assert!(user.take_icon_band_resize());
    assert!(!user.take_icon_band_resize());

    let reopened = open(&mut user, class, TileColumn::Rightmost);
    assert_eq!(user.get_window_rect(reopened), Ok(Rect::new(0, 0, 240, 122)));
    assert_eq!(user.icon_slot_at_point(bottom_row), Some(1));
    assert!(user.take_icon_band_resize());
}

#[test]
fn reopening_a_tile_uses_the_band_after_the_visibility_change() {
    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let tile = open(&mut user, class, TileColumn::Rightmost);
    let normal = Rect::new(0, 0, 240, 122);

    assert_eq!(user.show_window(tile, false), Ok(true));
    assert_eq!(user.icon_band_height(), 0);
    assert_eq!(user.show_window(tile, true), Ok(false));
    assert_eq!(user.get_window_rect(tile), Ok(normal));

    user.show_window_mode(tile, ShowWindowMode::IconSlot(3)).unwrap();
    assert_eq!(user.icon_band_height(), 56);
    assert_eq!(user.open_icon(tile), Ok(true));
    assert_eq!(user.icon_band_height(), 28);
    assert_eq!(user.get_window_rect(tile), Ok(normal));

    user.show_window_mode(tile, ShowWindowMode::IconSlot(3)).unwrap();
    user.send_message(tile, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(50, 80));
    assert_eq!(user.icon_band_height(), 28);
    assert_eq!(user.get_window_rect(tile), Ok(normal));
}

#[test]
fn destroying_a_window_compacts_only_the_released_icon_row_in_slot_order() {
    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    assert_eq!(user.icon_band_height(), 28);
    let mut icons = [WindowHandle::DESKTOP; 4];
    for (entry, slot) in icons.iter_mut().zip([5, 1, 3, 0]) {
        *entry = create_hidden(&mut user, class);
        user.show_window_mode(*entry, ShowWindowMode::IconSlot(slot)).unwrap();
    }
    let child_class = user.register_class(b"Icon child", Class { procedure: |user, message| {
        if message.id == WM_MOVE && message.client_point.y == 123 {
            let child = message.window.unwrap();
            assert!(user.icon_window_at_slot(0).is_some());
            assert!(user.icon_window_at_slot(2).is_some());
            assert_eq!(user.icon_window_at_slot(5), None);
            assert_eq!(user.client_to_screen(child, Point::default()), Ok(message.client_point));
            user.set_window_data(child, message.client_point.y as u32).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let child = user.create_window(WindowSpec {
        class: child_class, parent: Some(icons[0]), rect: Rect::new(1, 1, 9, 9),
        title: b"", visible: true,
    }).unwrap();
    let hidden = create_hidden(&mut user, class);
    user.destroy_window(hidden).unwrap();
    assert_eq!(user.icon_window_at_slot(5), Some(icons[0]));
    assert_eq!(user.icon_window_at_slot(3), Some(icons[2]));

    let fifth = create_hidden(&mut user, class);
    user.show_window(fifth, true).unwrap();
    user.destroy_window(fifth).unwrap();
    assert_eq!(user.icon_window_at_slot(5), Some(icons[0]));
    assert_eq!(user.icon_window_at_slot(3), Some(icons[2]));

    assert_eq!(user.icon_band_height(), 56);
    user.destroy_window(icons[3]).unwrap();
    assert_eq!(user.icon_band_height(), 28);
    assert_eq!(user.icon_window_at_slot(0), Some(icons[2]));
    assert_eq!(user.icon_window_at_slot(1), Some(icons[1]));
    assert_eq!(user.icon_window_at_slot(2), Some(icons[0]));
    assert_eq!(user.icon_window_at_slot(3), None);
    assert_eq!(user.icon_window_at_slot(5), None);
    assert_eq!(user.window_data(child), Ok(123));
    user.open_icon(icons[0]).unwrap();
    user.close_window(icons[0]).unwrap();
    assert_eq!(user.icon_window_at_slot(2), Some(icons[0]));
}

#[test]
fn releasing_an_icon_row_expands_the_tiled_work_area() {
    use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi};

    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let mut icons = [WindowHandle::DESKTOP; 4];
    for (entry, slot) in icons.iter_mut().zip([0, 1, 2, 3]) {
        *entry = create_hidden(&mut user, class);
        user.show_window_mode(*entry, ShowWindowMode::IconSlot(slot)).unwrap();
    }

    let mut pixels = [ColorRef::WHITE.raw(); 240 * 150];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(240, 150, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    user.set_sys_colors(&[(COLOR_BACKGROUND, ColorRef::BLACK)]).unwrap();
    let row = Rect::new(0, 94, 240, 122);
    let sample = Point::new(120, 110);
    user.erase_tiled_background(row, &mut gdi, display).unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::WHITE));
    let tile = open(&mut user, class, TileColumn::Rightmost);
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 0, 240, 94)));
    user.destroy_window(tile).unwrap();

    let cached = user.get_window_dc(icons[1], &mut gdi, display).unwrap();
    assert!(user.release_dc_by_handle(cached, &mut gdi).unwrap());
    user.destroy_window(icons[0]).unwrap();
    let rebound = user.get_window_dc(icons[1], &mut gdi, display).unwrap();
    assert_ne!(rebound, cached);
    assert!(user.release_dc_by_handle(rebound, &mut gdi).unwrap());
    user.erase_tiled_background(row, &mut gdi, display).unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(ColorRef::BLACK));
    let tile = open(&mut user, class, TileColumn::Rightmost);
    // The fourth participant reserves a second row before it is placed.
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 0, 240, 94)));
}

#[test]
fn opening_a_tile_refits_existing_columns_to_the_reserved_icon_band() {
    let mut user = User::new(240, 150);
    let class = user.register_class(b"Tile", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        if message.id == WM_SIZE && user.window_data(window) == Ok(1) {
            for column in 0..2 {
                let survivor = user.previous_tiled_window(column, None).unwrap();
                assert_eq!(user.get_window_rect(survivor).unwrap().bottom, 122);
            }
            user.set_window_data(window, message.client_point.y as u32).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let icon = create_hidden(&mut user, class);
    user.show_window_mode(icon, ShowWindowMode::IconSlot(0)).unwrap();

    let lower = open(&mut user, class, TileColumn::Rightmost);
    assert_eq!(user.icon_band_height(), 56);
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 120, 94)));
    let upper = user.get_window_rect(right).unwrap();
    let lower_rect = user.get_window_rect(lower).unwrap();
    assert_eq!(upper.bottom, lower_rect.top);
    assert_eq!(lower_rect.bottom, 94);

    user.set_window_data(left, 1).unwrap();
    user.set_window_data(right, 1).unwrap();
    user.destroy_window(lower).unwrap();
    assert_eq!(user.icon_band_height(), 28);
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 120, 122)));
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(120, 0, 240, 122)));
    assert_eq!(user.window_data(left), Ok(122));
    assert_eq!(user.window_data(right), Ok(122));
    user.destroy_window(icon).unwrap();
    let new = open(&mut user, class, TileColumn::Rightmost);
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 120, 122)));
    assert_eq!(user.get_window_rect(new).unwrap().bottom, 122);
}

#[test]
fn iconification_search_starts_at_tile_column_and_wraps_within_the_band() {
    let mut user = User::new(300, 180);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let first_slot = create_hidden(&mut user, class);
    user.show_window_mode(first_slot, ShowWindowMode::IconSlot(0)).unwrap();
    user.close_window(right).unwrap();
    assert_eq!(user.icon_window_at_slot(2), Some(right));
    user.open_icon(right).unwrap();
    user.destroy_window(first_slot).unwrap();
    let blocker = create_hidden(&mut user, class);
    user.show_window_mode(blocker, ShowWindowMode::IconSlot(2)).unwrap();
    user.close_window(right).unwrap();
    assert_eq!(user.icon_window_at_slot(0), Some(right));
    assert_eq!(user.icon_window_at_slot(2), Some(blocker));
}

#[test]
fn tiled_client_calculation_validates_every_tile_before_publication() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"TileClient",
            Class {
                procedure: |user, message| {
                    if message.id != WM_NCCALCSIZE {
                        return user.def_window_proc(message);
                    }
                    let window = message.window.unwrap();
                    let outer = user.non_client_calc_rect(window).unwrap();
                    if outer.right - outer.left > 8 {
                        assert_ne!(user.get_window_rect(window), Ok(outer));
                        assert_eq!(
                            user.show_window(window, false),
                            Err(Error::Graphics(dcpu32_gdi::Error::InUse))
                        );
                        let inset = if user.window_data(window).unwrap() == 1 { 8 } else { 3 };
                        let mut client = outer;
                        client.left += inset;
                        client.top += 5;
                        user.set_non_client_calc_rect(window, client).unwrap();
                    }
                    0
                },
            },
        )
        .unwrap();
    let child_class = user
        .register_class(b"Child", Class { procedure: User::def_window_proc })
        .unwrap();
    let first = open(&mut user, class, TileColumn::Rightmost);
    let original = user.get_window_rect(first).unwrap();
    let child = user
        .create_window(WindowSpec {
            class: child_class,
            parent: Some(first),
            rect: Rect::new(i32::MAX - 8, 0, i32::MAX - 4, 1),
            title: b"",
            visible: true,
        })
        .unwrap();
    let child_before = user.get_window_rect(child).unwrap();
    let second = create_hidden(&mut user, class);
    let column = ShowWindowMode::Column(TileColumn::NewRightmost);
    user.set_window_data(first, 1).unwrap();
    assert_eq!(user.show_window_mode(second, column), Err(Error::InvalidParameter));
    assert_eq!(user.get_window_rect(first), Ok(original));
    assert_eq!(user.get_client_rect(first), Ok(Rect::new(0, 0, 637, 267)));
    assert_eq!(user.get_window_rect(child), Ok(child_before));
    assert_eq!(user.get_window_rect(second), Ok(Rect::new(0, 0, 1, 1)));
    assert!(!user.is_window_visible(second));

    user.set_window_data(first, 0).unwrap();
    assert_eq!(user.show_window_mode(second, column), Ok(false));
    assert_eq!(user.get_window_rect(first), Ok(Rect::new(0, 0, 320, 272)));
    assert_eq!(user.get_client_rect(first), Ok(Rect::new(0, 0, 317, 267)));
    assert_eq!(user.client_to_screen(second, Point::new(0, 0)), Ok(Point::new(323, 5)));
    assert_eq!(user.get_window_rect(child), Ok(child_before));
}

#[test]
fn closing_a_tile_notifies_a_survivor_when_its_client_origin_moves() {
    let mut user = User::new(100, 100);
    let class = user.register_class(b"Tile", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        if message.id == WM_NCCALCSIZE {
            let mut client = user.non_client_calc_rect(window).unwrap();
            client.left += (client.right - client.left) / 10;
            user.set_non_client_calc_rect(window, client).unwrap();
            return 0;
        }
        if message.id == WM_MOVE {
            user.set_window_data(window, message.client_point.x as u32).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let survivor = open(&mut user, class, TileColumn::Rightmost);
    let removed = open(&mut user, class, TileColumn::NewRightmost);
    assert_eq!(user.client_to_screen(survivor, Point::new(0, 0)), Ok(Point::new(5, 0)));
    let child = user.create_window(WindowSpec {
        class, parent: Some(survivor), rect: Rect::new(4, 5, 24, 25), title: b"", visible: true,
    }).unwrap();
    let grandchild = user.create_window(WindowSpec {
        class, parent: Some(child), rect: Rect::new(1, 2, 11, 12), title: b"", visible: true,
    }).unwrap();
    for window in [survivor, child, grandchild] {
        user.set_window_data(window, 0).unwrap();
    }
    user.destroy_window(removed).unwrap();
    assert_eq!(user.client_to_screen(survivor, Point::new(0, 0)), Ok(Point::new(10, 0)));
    assert_eq!(user.window_data(survivor), Ok(10));
    assert_eq!(user.window_data(child), Ok(16));
    assert_eq!(user.window_data(grandchild), Ok(18));
}

#[test]
fn tile_reflow_does_not_repeat_size_after_a_move_handler_changes_the_frame() {
    let mut user = User::new(160, 100);
    let class = user.register_class(b"Tile", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        match (message.id, user.window_data(window).unwrap()) {
            (WM_MOVE, 1) => {
                user.set_window_data(window, 2).unwrap();
                let style = user.get_window_long(window, GWL_STYLE).unwrap();
                user.set_window_long(window, GWL_STYLE, style | WS_BORDER).unwrap();
            }
            (WM_SIZE, count) if count >= 2 => {
                user.set_window_data(window, count + 1).unwrap();
            }
            _ => {}
        }
        user.def_window_proc(message)
    }}).unwrap();
    let removed = open(&mut user, class, TileColumn::Rightmost);
    let survivor = open(&mut user, class, TileColumn::NewRightmost);
    user.set_window_data(survivor, 1).unwrap();
    user.destroy_window(removed).unwrap();
    assert_eq!(user.get_window_rect(survivor), Ok(Rect::new(0, 0, 160, 72)));
    assert_eq!(user.window_data(survivor), Ok(3));
}

#[test]
fn destroying_a_session_tile_commits_reflow_before_release_callbacks() {
    use std::cell::Cell;

    thread_local! {
        static NEXT_ID: Cell<u32> = const { Cell::new(1) };
        static RELEASE_ATTEMPTS: Cell<u32> = const { Cell::new(0) };
        static REMOVED: Cell<Option<WindowHandle>> = const { Cell::new(None) };
    }

    let mut user = User::new(640, 300).with_window_session(WindowSession {
        process: || Ok(1),
        acquire: |previous| Ok(previous.unwrap_or_else(|| {
            let id = NEXT_ID.get();
            NEXT_ID.set(id + 1);
            SessionWindow { id, process: 1 }
        })),
        update_focus: |_, _| Ok(None),
        capture_owner: || Ok(None),
        update_capture: |_, _| Ok(None),
        update_system_modal: |_, _| Ok(None),
        caret_position: || Ok(dcpu32_win_user::Point::default()),
        update_caret: |_, _| Ok(true),
        publish_popup_owner: |_, _| Ok(()),
        publish_window_relation: |_, _, _| Ok(()),
        read_parent_client: |_, _| Err(Error::Unsupported),
        notify_popup_owner_visibility: |_, _| Ok(()),
        publish_structural_parent: |_, _| Ok(()),
        raise_child: |_| Ok(()),
        publish_client_bounds: |_| Ok(()),
        publish_child_pointer_bounds: |_| Ok(()),
        update_property_atom: |_, _, _| Ok(()),
        publish_classes: |_| Ok(0),
        publish_top_level: |_| Ok(()),
        send_size_box_command: |_, _, _, _, _| Err(Error::Unsupported),
        send_broadcast: |_, _, _, _| Err(Error::Unsupported),
        prepare_release: |user, window, _| {
            assert_eq!(user.destroy_window(window), Err(Error::InvalidWindow));
            REMOVED.set(Some(window));
            Ok(())
        },
        release: |release, removed| {
            let Some(release) = release else {
                return Ok(());
            };
            let attempts = RELEASE_ATTEMPTS.get();
            RELEASE_ATTEMPTS.set(attempts + 1);
            if attempts == 0 {
                return Err(Error::WindowSession(5));
            }
            let user = release.commit();
            assert_eq!(user.session_handle(removed), Err(Error::InvalidWindow));
            assert!(!user.is_fullscreen(REMOVED.get().unwrap()));
            let survivor = user.find_window(None, Some(b"Survivor")).unwrap();
            let identity = user.session_window(survivor).unwrap();
            user.dispatch_local_sent_message(identity, Message::application(WM_USER, 0, 0))
                .unwrap();
            Ok(())
        },
    });
    let class = user.register_class(b"Tile", Class {
        procedure: |user, message| {
            let window = message.window.unwrap();
            if message.id == WM_NCCALCSIZE {
                let mut client = user.non_client_calc_rect(window).unwrap();
                let width = client.right - client.left;
                if width >= 320 {
                    client.left += match (width, user.window_data(window).unwrap()) {
                        (640, 1) => 12,
                        (640, _) => 6,
                        _ => 3,
                    };
                    user.set_non_client_calc_rect(window, client).unwrap();
                }
                return 0;
            }
            if message.id == WM_USER {
                assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 0, 640, 272)));
                assert_eq!(user.client_to_screen(window, Point::new(0, 0)), Ok(Point::new(6, 0)));
                assert_eq!(user.show_window(window, true), Ok(true));
                user.set_window_data(window, 2).unwrap();
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let survivor = open(&mut user, class, TileColumn::Rightmost);
    user.set_window_text(survivor, b"Survivor").unwrap();
    let removed = open(&mut user, class, TileColumn::NewRightmost);
    user.show_window_mode(removed, ShowWindowMode::Fullscreen).unwrap();
    let identity = user.session_window(removed).unwrap();
    let child = user.create_window(WindowSpec {
        class,
        parent: Some(survivor),
        rect: Rect::new(i32::MAX - 12, 0, i32::MAX - 8, 1),
        title: b"",
        visible: true,
    }).unwrap();
    let old_child = user.get_window_rect(child).unwrap();

    user.set_window_data(survivor, 1).unwrap();
    assert_eq!(user.destroy_window(removed), Err(Error::InvalidParameter));
    assert_eq!(RELEASE_ATTEMPTS.get(), 0);
    user.set_window_data(survivor, 0).unwrap();
    assert_eq!(user.destroy_window(removed), Err(Error::WindowSession(5)));
    assert_eq!(user.session_handle(identity), Ok(removed));
    assert!(user.is_fullscreen(removed));
    assert!(user.is_window_visible(removed));
    assert_eq!(user.get_window_rect(survivor), Ok(Rect::new(0, 0, 320, 272)));
    assert_eq!(user.get_window_rect(child), Ok(old_child));

    user.destroy_window(removed).unwrap();
    assert!(!user.is_window(removed));
    assert_eq!(RELEASE_ATTEMPTS.get(), 2);
    assert_eq!(user.window_data(survivor), Ok(2));
    assert_eq!(user.get_window_rect(child).unwrap().left, old_child.left + 3);
}

#[test]
fn exchanging_tiles_copies_both_clients_from_the_same_surface_snapshot() {
    use dcpu32_gdi::{ColorRef, Gdi};

    let mut user = User::new(240, 100);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let original_left = user.get_window_rect(left).unwrap();
    let original_right = user.get_window_rect(right).unwrap();
    let mut pixels = [0; 240 * 100];
    let mut snapshot = [0; 240 * 100];
    let mut gdi = Gdi::new();
    gdi.replace_snapshot_workspace(Some(&mut snapshot));
    let bitmap = gdi.create_bitmap(240, 100, &mut pixels).unwrap();
    let display = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(display, bitmap).unwrap();
    let sample = Point::new(4, 6);
    let left_pixel = user.client_to_screen(left, sample).unwrap();
    let right_pixel = user.client_to_screen(right, sample).unwrap();
    let red = ColorRef::rgb(190, 0, 0);
    let blue = ColorRef::rgb(0, 0, 190);
    gdi.set_pixel(display, left_pixel, red).unwrap();
    gdi.set_pixel(display, right_pixel, blue).unwrap();
    for window in [left, right] {
        user.validate_rect(window, None).unwrap();
    }

    user.send_message(left, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    user.post_mouse(WM_LBUTTONUP, Point::new(180, 32), 0).unwrap();
    let event = user.peek_message(MessageFilter {
        window: None, range: Some((WM_LBUTTONUP, WM_LBUTTONUP)),
    }, true).unwrap();
    user.dispatch_message_on_display(event, &mut gdi, display).unwrap();
    assert_eq!(user.get_window_rect(left), Ok(original_right));
    assert_eq!(user.get_window_rect(right), Ok(original_left));
    assert_eq!(gdi.get_pixel(display, left_pixel), Ok(blue));
    assert_eq!(gdi.get_pixel(display, right_pixel), Ok(red));
    assert_eq!(user.get_update_rect(left), Ok(None));
    assert_eq!(user.get_update_rect(right), Ok(None));
    assert_eq!(gdi.replace_snapshot_workspace(None).unwrap().len(), 240 * 100);

    user.send_message(left, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    user.post_mouse(WM_LBUTTONUP, Point::new(60, 32), 0).unwrap();
    let event = user.peek_message(MessageFilter {
        window: None, range: Some((WM_LBUTTONUP, WM_LBUTTONUP)),
    }, true).unwrap();
    user.dispatch_message_on_display(event, &mut gdi, display).unwrap();
    assert_eq!(user.get_window_rect(left), Ok(original_left));
    assert_eq!(user.get_window_rect(right), Ok(original_right));
    assert_eq!(gdi.get_pixel(display, left_pixel), Ok(blue));
    assert_eq!(gdi.get_pixel(display, right_pixel), Ok(red));
    assert_eq!(user.get_update_rect(left), user.get_client_rect(left).map(Some));
    assert_eq!(user.get_update_rect(right), user.get_client_rect(right).map(Some));
}

#[test]
fn dragging_between_icon_strip_and_tiles_preserves_only_visible_peer_pixels() {
    use dcpu32_gdi::{ColorRef, Gdi};

    let mut user = User::new(240, 100);
    let class = user.register_class(b"Tile", Class { procedure: User::def_window_proc }).unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let survivor = open(&mut user, class, TileColumn::NewRightmost);
    let sample = Point::new(8, 6);
    let hidden = Point::new(4, 6);
    let old_sample = user.client_to_screen(survivor, sample).unwrap();
    let old_hidden = user.client_to_screen(survivor, hidden).unwrap();
    let popup = user.create_popup_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(old_hidden.x, old_hidden.y, old_hidden.x + 1, old_hidden.y + 1),
        title: b"",
        visible: true,
    }, Some(left)).unwrap();
    assert_eq!(user.window_from_point(old_hidden), Some(popup));

    let mut pixels = [0; 240 * 100];
    let mut snapshot = [0; 240 * 100];
    let mut gdi = Gdi::new();
    gdi.replace_snapshot_workspace(Some(&mut snapshot));
    let bitmap = gdi.create_bitmap(240, 100, &mut pixels).unwrap();
    let display = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(display, bitmap).unwrap();
    let red = ColorRef::rgb(190, 0, 0);
    let blue = ColorRef::rgb(0, 0, 190);
    gdi.set_pixel(display, old_sample, red).unwrap();
    gdi.set_pixel(display, old_hidden, blue).unwrap();
    user.validate_rect(survivor, None).unwrap();

    let drop = |user: &mut User, gdi: &mut Gdi<'_>, point| {
        user.send_message(left, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
        user.post_mouse(WM_LBUTTONUP, point, 0).unwrap();
        let event = user.peek_message(MessageFilter {
            window: None, range: Some((WM_LBUTTONUP, WM_LBUTTONUP)),
        }, true).unwrap();
        user.dispatch_message_on_display(event, gdi, display).unwrap();
    };
    drop(&mut user, &mut gdi, Point::new(40, 90));
    assert!(user.is_iconic(left));
    assert!(!user.is_window_visible(popup));
    assert_eq!(user.client_to_screen(survivor, sample), Ok(sample));
    // The old framebuffer under the popup belongs to the popup.
    user.paint(survivor, &mut gdi, display, |gdi, dc, _| {
        assert_eq!(gdi.get_pixel(dc, hidden), Ok(ColorRef::BLACK));
        assert!(gdi.get_pixel(dc, sample).is_err());
        Ok(())
    }).unwrap();
    assert_eq!(gdi.get_pixel(display, sample), Ok(red));
    assert_eq!(gdi.get_pixel(display, hidden), Ok(ColorRef::BLACK));

    gdi.set_pixel(display, old_sample, ColorRef::BLACK).unwrap();
    drop(&mut user, &mut gdi, Point::new(1, 32));
    assert!(!user.is_iconic(left));
    assert_eq!(user.client_to_screen(survivor, sample), Ok(old_sample));
    assert_eq!(gdi.get_pixel(display, old_sample), Ok(red));
}

#[test]
fn direct_display_commands_preserve_tiles_before_visibility_notifications() {
    use dcpu32_gdi::{ColorRef, Gdi};

    let mut user = User::new(240, 100);
    let class = user.register_class(b"Tile", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        if message.id == WM_SHOWWINDOW && user.window_data(window) == Ok(1) {
            assert!(user.is_window_visible(window));
            let survivor = user.find_window(Some(b"Tile"), Some(b"Survivor")).unwrap();
            assert_eq!(user.get_update_rect(survivor), Ok(None));
            user.set_window_data(window, 2).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let survivor = open(&mut user, class, TileColumn::NewRightmost);
    user.set_window_text(survivor, b"Survivor").unwrap();
    let sample = Point::new(8, 6);
    let old_sample = user.client_to_screen(survivor, sample).unwrap();
    let mut pixels = [0; 240 * 100];
    let mut snapshot = [0; 240 * 100];
    let mut gdi = Gdi::new();
    gdi.replace_snapshot_workspace(Some(&mut snapshot));
    let bitmap = gdi.create_bitmap(240, 100, &mut pixels).unwrap();
    let display = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(display, bitmap).unwrap();
    let red = ColorRef::rgb(190, 0, 0);
    gdi.set_pixel(display, old_sample, red).unwrap();
    user.validate_rect(survivor, None).unwrap();

    assert_eq!(user.close_window_on_display(left, &mut gdi, display), Ok(true));
    assert!(user.is_iconic(left));
    assert_eq!(user.client_to_screen(survivor, sample), Ok(sample));
    assert_eq!(gdi.get_pixel(display, sample), Ok(red));
    assert_eq!(user.get_update_rect(survivor), Ok(Some(Rect::new(120, 0, 240, 72))));

    assert_eq!(user.open_icon_on_display(left, &mut gdi, display), Ok(true));
    assert!(!user.is_iconic(left));
    assert_eq!(user.get_update_rect(survivor), Ok(Some(Rect::new(120, 0, 240, 36))));
    assert_eq!(gdi.get_pixel(display, sample), Ok(red));

    let next = create_hidden(&mut user, class);
    user.set_window_data(next, 1).unwrap();
    assert_eq!(user.show_window_mode_on_display(next, ShowWindowMode::Column(TileColumn::NewRightmost), &mut gdi, display), Ok(false));
    assert_eq!(user.get_window_rect(survivor), Ok(Rect::new(0, 0, 120, 36)));
    assert_eq!(user.get_update_rect(survivor), Ok(None));
    assert_eq!(user.window_data(next), Ok(2));
    assert_eq!(gdi.get_pixel(display, sample), Ok(red));
}

#[test]
fn dragging_a_caption_to_the_center_swaps_tiles_on_release() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let style = user.get_window_long(left, GWL_STYLE).unwrap();
    user.set_window_long(left, GWL_STYLE, style | WS_CAPTION)
        .unwrap();
    let left_rect = user.get_window_rect(left).unwrap();
    let right_rect = user.get_window_rect(right).unwrap();
    let caption = Point::new(10, 5);
    let center = Point::new(500, 100);
    user.post_mouse(WM_LBUTTONDOWN, caption, 0).unwrap();
    tile_input(&mut user, WM_NCLBUTTONDOWN);
    tile_mouse(&mut user, WM_MOUSEMOVE, center);
    assert_eq!(user.window_move_outline(), Some(right_rect));
    assert_eq!(user.get_window_rect(left), Ok(left_rect));
    assert_eq!(user.get_window_rect(right), Ok(right_rect));
    tile_key(&mut user, 0x1b);
    assert_eq!(user.get_window_rect(left), Ok(left_rect));
    assert_eq!(user.get_capture(), None);

    user.send_message(left, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, center);
    assert_eq!(user.get_window_rect(left), Ok(right_rect));
    assert_eq!(user.get_window_rect(right), Ok(left_rect));
    assert_eq!(user.window_move_outline(), None);
}

#[test]
fn dropping_next_to_rows_and_columns_inserts_a_tile_at_the_selected_edge() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let tile = open(&mut user, class, TileColumn::Rightmost);
    let upper = open(&mut user, class, TileColumn::NewRightmost);
    let lower = open(&mut user, class, TileColumn::Rightmost);
    user.send_message(tile, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(480, 132));
    assert_eq!(user.get_window_rect(upper), Ok(Rect::new(0, 0, 640, 68)));
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 68, 640, 136)));
    assert_eq!(user.get_window_rect(lower), Ok(Rect::new(0, 136, 640, 272)));

    user.send_message(tile, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(2, 36));
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 0, 320, 272)));
    assert_eq!(user.get_window_rect(upper), Ok(Rect::new(320, 0, 640, 136)));
    assert_eq!(
        user.get_window_rect(lower),
        Ok(Rect::new(320, 136, 640, 272))
    );

    user.send_message(upper, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(638, 36));
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 0, 213, 272)));
    assert_eq!(user.get_window_rect(lower), Ok(Rect::new(213, 0, 426, 272)));
    assert_eq!(user.get_window_rect(upper), Ok(Rect::new(426, 0, 640, 272)));
}

#[test]
fn icon_drag_rejects_occupied_slots_and_replaces_the_destination_tile() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let icon = open(&mut user, class, TileColumn::Rightmost);
    let tile = open(&mut user, class, TileColumn::NewRightmost);
    assert_eq!(user.close_window(icon), Ok(true));
    let blocker = create_hidden(&mut user, class);
    user.show_window_mode(blocker, ShowWindowMode::IconSlot(1))
        .unwrap();
    assert_eq!(user.set_capture(icon), Err(Error::InvalidWindow));

    tile_mouse(&mut user, WM_LBUTTONDOWN, Point::new(40, 290));
    assert_eq!(user.get_capture(), Some(icon));
    tile_mouse(&mut user, WM_MOUSEMOVE, Point::new(120, 290));
    assert_eq!(user.window_move_outline(), None);
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(120, 290));
    assert_eq!(user.get_window_rect(icon), Ok(Rect::new(0, 272, 80, 300)));

    user.send_message(icon, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    for _ in 0..15 {
        tile_key(&mut user, 0x27);
    }
    assert_eq!(
        user.window_move_outline(),
        Some(Rect::new(160, 272, 240, 300))
    );
    tile_key(&mut user, 0x0d);
    let slot = user.get_window_rect(icon).unwrap();
    assert_eq!(slot, Rect::new(160, 272, 240, 300));

    user.send_message(icon, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(320, 136));
    assert!(!user.is_iconic(icon));
    assert!(user.is_iconic(tile));
    assert_eq!(user.get_window_rect(icon), Ok(Rect::new(0, 0, 640, 272)));
    assert_eq!(user.get_window_rect(tile), Ok(slot));

    user.send_message(icon, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(280, 290));
    assert!(user.is_iconic(icon));
    assert_eq!(
        user.get_window_rect(icon),
        Ok(Rect::new(240, 272, 320, 300))
    );
    user.send_message(tile, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(50, 80));
    assert!(!user.is_iconic(tile));
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 0, 640, 272)));
}

#[test]
fn tiled_size_redistributes_columns_when_the_nearest_one_is_too_narrow() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let first = open(&mut user, class, TileColumn::Rightmost);
    let second = open(&mut user, class, TileColumn::NewRightmost);
    let third = open(&mut user, class, TileColumn::NewRightmost);
    let fourth = open(&mut user, class, TileColumn::NewRightmost);
    let lower_second = open(&mut user, class, TileColumn::Numbered(1));
    let before = [first, second, lower_second, third, fourth]
        .map(|window| user.get_window_rect(window).unwrap());
    assert_eq!(before.map(|rect| rect.left), [0, 320, 320, 480, 560]);
    user.send_message(second, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    tile_key(&mut user, 0x26); // The desktop's top edge cannot be selected.
    tile_key(&mut user, 0x27);
    tile_key(&mut user, 0x27);
    let outline = Rect::new(320, 0, 488, 136);
    assert_eq!(
        user.window_move_preview(),
        Some((outline, Some(Rect::new(487, 0, 488, 272))))
    );
    assert_eq!(user.get_window_rect(second), Ok(before[1]));
    assert_eq!(user.get_window_rect(third), Ok(before[3]));
    tile_key(&mut user, 0x0d);
    let after = [first, second, lower_second, third, fourth]
        .map(|window| user.get_window_rect(window).unwrap());
    assert_eq!(
        after,
        [
            before[0],
            outline,
            Rect::new(320, 136, 488, 272),
            Rect::new(488, 0, 564, 272),
            Rect::new(564, 0, 640, 272),
        ]
    );
    assert_eq!(user.get_capture(), None);
}

#[test]
fn tiled_size_redistributes_local_rows_and_leaves_other_columns_intact() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let larger = open(&mut user, class, TileColumn::Rightmost);
    let peer = open(&mut user, class, TileColumn::NewRightmost);
    let active = open(&mut user, class, TileColumn::Numbered(0));
    let third = open(&mut user, class, TileColumn::Numbered(0));
    let fourth = open(&mut user, class, TileColumn::Numbered(0));
    user.send_message(third, WM_SYSCOMMAND, SC_SIZE, 0).unwrap();
    for key in [0x28, 0x26, 0x0d] {
        tile_key(&mut user, key);
    }
    assert_eq!(user.get_window_rect(third), Ok(Rect::new(0, 204, 320, 230)));
    assert_eq!(
        user.get_window_rect(fourth),
        Ok(Rect::new(0, 230, 320, 272))
    );
    user.send_message(active, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    for key in [0x28, 0x28, 0x28, 0x28] {
        tile_key(&mut user, key);
    }
    assert_eq!(
        user.window_move_outline(),
        Some(Rect::new(0, 136, 320, 228))
    );
    assert_eq!(
        user.get_window_rect(active),
        Ok(Rect::new(0, 136, 320, 204))
    );
    tile_key(&mut user, 0x1b);
    assert_eq!(
        user.get_window_rect(active),
        Ok(Rect::new(0, 136, 320, 204))
    );

    user.send_message(active, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    for key in [0x28, 0x28, 0x28, 0x28, 0x0d] {
        tile_key(&mut user, key);
    }
    assert_eq!(user.get_window_rect(larger), Ok(Rect::new(0, 0, 320, 136)));
    assert_eq!(
        user.get_window_rect(active),
        Ok(Rect::new(0, 136, 320, 228))
    );
    assert_eq!(user.get_window_rect(third), Ok(Rect::new(0, 228, 320, 249)));
    assert_eq!(
        user.get_window_rect(fourth),
        Ok(Rect::new(0, 249, 320, 272))
    );
    assert_eq!(user.get_window_rect(peer), Ok(Rect::new(320, 0, 640, 272)));
}

#[test]
fn tiled_grow_box_selects_shared_edges_and_commits_both_axes() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let upper = open(&mut user, class, TileColumn::NewRightmost);
    let lower = open(&mut user, class, TileColumn::Rightmost);
    let style = user.get_window_long(lower, GWL_STYLE).unwrap();
    user.set_window_long(lower, GWL_STYLE, style | WS_CAPTION | WS_SIZEBOX)
        .unwrap();
    user.post_mouse(WM_LBUTTONDOWN, Point::new(635, 140), 0)
        .unwrap();
    tile_input(&mut user, WM_NCLBUTTONDOWN);
    assert_eq!(user.get_capture(), Some(lower));

    let pointer = Point::new(312, 128);
    user.post_mouse(WM_MOUSEMOVE, pointer, 0).unwrap();
    tile_input(&mut user, WM_MOUSEMOVE);
    let resized = Rect::new(312, 128, 640, 272);
    assert_eq!(
        user.window_move_preview(),
        Some((resized, Some(Rect::new(312, 0, 313, 272))))
    );
    assert_eq!(
        user.get_window_rect(lower),
        Ok(Rect::new(320, 136, 640, 272))
    );
    user.post_mouse(WM_LBUTTONUP, pointer, 0).unwrap();
    tile_input(&mut user, WM_LBUTTONUP);
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 312, 272)));
    assert_eq!(user.get_window_rect(upper), Ok(Rect::new(312, 0, 640, 128)));
    assert_eq!(user.get_window_rect(lower), Ok(resized));
    assert_eq!(user.window_move_preview(), None);
}

#[test]
fn column_modes_split_local_rows_and_columns_and_retile_on_removal() {
    let mut user = User::new(401, 101);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: |user, msg| {
                    if msg.id == WM_SIZE && msg.wparam == SIZENORMAL {
                        let window = msg.window.unwrap();
                        let client = user.get_client_rect(window).unwrap();
                        assert_eq!(msg.client_point, Point::new(client.right, client.bottom));
                        user.set_window_data(window, client.bottom as u32).unwrap();
                    }
                    user.def_window_proc(msg)
                },
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 401, 73)));
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let lower_right = open(&mut user, class, TileColumn::Rightmost);
    let lower_left = open(&mut user, class, TileColumn::Numbered(0));
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 200, 36)));
    assert_eq!(
        user.get_window_rect(lower_left),
        Ok(Rect::new(0, 36, 200, 73))
    );
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(200, 0, 401, 36)));
    assert_eq!(
        user.get_window_rect(lower_right),
        Ok(Rect::new(200, 36, 401, 73))
    );
    assert_eq!(user.window_data(lower_right), Ok(37));
    let far_right = open(&mut user, class, TileColumn::Numbered(10));
    assert_eq!(
        user.get_window_rect(far_right),
        Ok(Rect::new(300, 0, 401, 73))
    );
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(200, 0, 300, 36)));
    assert_eq!(user.window_from_point(Point::new(395, 70)), Some(far_right));
    assert_eq!(
        user.show_window_mode(right, ShowWindowMode::Column(TileColumn::NewRightmost)),
        Ok(true)
    );
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(200, 0, 300, 36)));

    user.close_window(lower_right).unwrap();
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(200, 0, 300, 73)));
    assert_eq!(user.window_data(right), Ok(73));
    user.destroy_window(far_right).unwrap();
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(200, 0, 401, 73)));
    user.show_window_mode(lower_right, ShowWindowMode::IconSlot(0)).unwrap();
    user.open_icon(lower_right).unwrap();
    assert_eq!(
        user.get_window_rect(lower_right),
        Ok(Rect::new(0, 54, 200, 73))
    );

    let replacement = create_hidden(&mut user, class);
    assert_eq!(
        user.show_window_mode(replacement, ShowWindowMode::Swap(left)),
        Ok(false)
    );
    assert_eq!(
        user.get_window_rect(replacement),
        Ok(Rect::new(0, 0, 200, 36))
    );
    assert_eq!(
        user.move_window(replacement, Rect::new(4, 4, 5, 5)),
        Err(Error::Unsupported)
    );
    user.show_window(replacement, false).unwrap();
    assert_eq!(
        user.get_window_rect(lower_left),
        Ok(Rect::new(0, 0, 200, 54))
    );
    user.show_window(replacement, true).unwrap();
    assert_eq!(
        user.get_window_rect(replacement),
        Ok(Rect::new(200, 36, 401, 73))
    );
}

#[test]
fn restoring_a_tile_uses_the_icons_x_coordinate_in_the_current_layout() {
    let mut user = User::new(160, 108);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let window = open(&mut user, class, TileColumn::Rightmost);
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(80, 26, 160, 52)));

    assert_eq!(user.close_window(window), Ok(true));
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 80, 80, 108)));
    assert_eq!(user.open_icon(window), Ok(true));
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 26, 80, 52)));
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(80, 0, 160, 52)));

    user.show_window_mode(window, ShowWindowMode::IconSlot(1))
        .unwrap();
    assert_eq!(
        user.get_window_rect(window),
        Ok(Rect::new(80, 80, 160, 108))
    );
    user.send_message(window, WM_SYSCOMMAND, SC_ICON, 0)
        .unwrap();
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(80, 26, 160, 52)));

    user.show_window_mode(window, ShowWindowMode::IconSlot(1))
        .unwrap();
    user.destroy_window(left).unwrap();
    assert_eq!(user.open_icon(window), Ok(true));
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 40, 160, 80)));
}

#[test]
fn a_one_pixel_neighbor_rebalances_the_available_axis() {
    for column in [TileColumn::Rightmost, TileColumn::NewRightmost] {
        let mut user = User::new(5, 33);
        let class = user
            .register_class(
                b"Tile",
                Class {
                    procedure: User::def_window_proc,
                },
            )
            .unwrap();
        let windows: [_; 5] = core::array::from_fn(|_| open(&mut user, class, column));
        for (index, window) in windows.into_iter().enumerate() {
            let start = index as i32;
            let expected = if column == TileColumn::Rightmost {
                Rect::new(0, start, 5, start + 1)
            } else {
                Rect::new(start, 0, start + 1, 5)
            };
            assert_eq!(user.get_window_rect(window), Ok(expected));
        }
    }
}

#[test]
fn column_capacity_is_atomic_and_zoom_retains_the_current_slot() {
    let mut user = User::new(2, 3);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Numbered(0));
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let hidden = create_hidden(&mut user, class);
    for column in [TileColumn::NewRightmost, TileColumn::Numbered(0)] {
        assert_eq!(
            user.show_window_mode(hidden, ShowWindowMode::Column(column)),
            Err(Error::Capacity)
        );
        assert!(!user.is_window_visible(hidden));
        assert_eq!(user.get_window_rect(right), Ok(Rect::new(1, 0, 2, 1)));
    }
    user.show_window_mode(left, ShowWindowMode::Fullscreen)
        .unwrap();
    user.destroy_window(right).unwrap();
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 2, 3)));
    user.send_message(left, WM_SYSCOMMAND, SC_ZOOM, 0).unwrap();
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 2, 1)));
}

#[test]
fn paint_queue_visits_tile_columns_left_to_right_and_rows_top_to_bottom() {
    let mut user = User::new(480, 320);
    let class = user.register_class(b"Paint tile", Class { procedure: User::def_window_proc }).unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let lower_left = open(&mut user, class, TileColumn::Numbered(0));
    let mut enumerated = Vec::new();
    assert!(user.enum_windows(0, |_, window, _| {
        enumerated.push(window);
        true
    }));
    assert_eq!(enumerated, [left, lower_left, right]);
    user.validate_rect(WindowHandle::DESKTOP, None).unwrap();
    let paints = MessageFilter { window: None, range: Some((WM_PAINT, WM_PAINT)) };
    for tile in [left, lower_left, right] {
        assert_eq!(user.peek_message(paints, true).unwrap().window, Some(tile));
        user.validate_rect(tile, None).unwrap();
    }
}
