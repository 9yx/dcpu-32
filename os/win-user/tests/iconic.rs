use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi};
use dcpu32_win_user::*;

#[test]
fn iconic_window_keeps_its_tree_and_restores_geometry_through_mouse_input() {
    let mut user = User::new(180, 110);
    let class = user
        .register_class(
            b"Icon",
            Class {
                procedure: |user, msg| {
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
    assert_eq!(user.close_window(owner), Ok(true));
    assert_eq!(user.close_window(owner), Ok(false));
    assert!(user.is_iconic(owner));
    assert!(user.is_window(child));
    assert!(!user.is_window_visible(child));
    assert!(!user.is_window_visible(popup));
    assert!(!user.any_popup());
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_active_window(), None);

    let icon = user.get_window_rect(owner).unwrap();
    assert_eq!(icon, Rect::new(0, 82, 80, 110));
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
    assert_eq!(user.get_window_rect(owner), Ok(original));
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
    assert!(user.is_window_visible(hidden));
    assert_eq!(
        user.show_window_mode(hidden, ShowWindowMode::OpenWithoutActivation),
        Ok(true)
    );
    assert!(!user.is_iconic(hidden));
    assert_eq!(user.get_window_rect(hidden), Ok(normal));
    assert_eq!(user.get_active_window(), Some(active));
    assert_eq!(
        user.show_window_mode(hidden, ShowWindowMode::Open),
        Ok(true)
    );
    assert_eq!(user.get_active_window(), Some(hidden));
}

#[test]
fn swap_replaces_visible_tiled_window_in_place_and_moves_its_tree_to_an_icon() {
    let mut user = User::new(180, 110);
    let class = user
        .register_class(
            b"Swap",
            Class {
                procedure: |user, msg| {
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
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_active_window(), Some(new));
    assert!(user.open_icon(old).unwrap());
    assert_eq!(user.get_window_rect(old), Ok(bounds));
    assert!(user.is_window_visible(child));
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
    assert!(!user.is_window_visible(second));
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
    assert!(!user.is_window_visible(first));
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
                        assert_eq!(user.is_window_visible(peer), msg.wparam == SIZEZOOMSHOW);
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
