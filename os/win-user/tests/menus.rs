use dcpu32_gdi::{font::RasterFont, ColorRef, Gdi, Rop3};
use dcpu32_win_user::{
    resources::{ResourceId, Resources},
    *,
};

const MODULE: &[u8; 368] = include_bytes!("fixtures/string-table.ne");
const MENU_ID: ResourceId<'static> = ResourceId::Number(1);

fn make_window(user: &mut User, procedure: WindowProc) -> WindowHandle {
    let class = user.register_class(b"menu", Class { procedure }).unwrap();
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 40, 30),
        title: b"menu",
        visible: true,
    })
    .unwrap()
}

fn make_item(kind: MenuItemKind, label: &[u8]) -> MenuItem<'_> {
    MenuItem {
        kind,
        label,
        availability: MenuAvailability::Enabled,
        checked: false,
    }
}

#[test]
fn load_edit_attach_and_release_nested_menu() {
    let resources = Resources::parse(MODULE).unwrap();
    let mut user = User::new(90, 60);
    let menu = user.load_menu(&resources, MENU_ID).unwrap().unwrap();
    let popup = user.get_sub_menu(menu, 0).unwrap().unwrap();
    assert_eq!(user.get_sub_menu(menu, u32::MAX), Ok(None));
    let mut label = [0xff; 5];
    assert_eq!(
        user.get_menu_string(menu, MenuSelector::Command(1), &mut label),
        Ok(4)
    );
    assert_eq!(&label, b"Clos\0");
    assert_eq!(
        user.menu_item(menu, MenuSelector::Command(3))
            .unwrap()
            .availability,
        MenuAvailability::Grayed
    );
    assert_eq!(
        user.menu_item(popup, MenuSelector::Position(2))
            .unwrap()
            .kind,
        MenuItemKind::Separator
    );
    assert_eq!(
        user.check_menu_item(menu, MenuSelector::Command(3), true),
        Ok(false)
    );

    let added = make_item(MenuItemKind::Command(u32::MAX), b"native command");
    user.change_menu(menu, MenuChange::Insert(MenuSelector::Command(2), added))
        .unwrap();
    assert_eq!(
        user.menu_item(popup, MenuSelector::Position(3)).unwrap(),
        added
    );
    user.change_menu(menu, MenuChange::Delete(MenuSelector::Command(u32::MAX)))
        .unwrap();
    assert_eq!(
        user.menu_item(popup, MenuSelector::Position(3))
            .unwrap()
            .kind,
        MenuItemKind::Command(2)
    );

    let cycle = MenuChange::Append(make_item(MenuItemKind::Popup(menu), b"cycle"));
    assert_eq!(user.change_menu(popup, cycle), Err(Error::InvalidParameter));
    assert_eq!(user.destroy_menu(popup), Err(Error::InvalidParameter));
    let window = make_window(&mut user, |_, _| 0);
    assert_eq!(user.set_menu(window, Some(menu)), Ok(None));
    assert_eq!(user.get_menu(window), Ok(Some(menu)));
    assert_eq!(user.destroy_menu(menu), Err(Error::InvalidParameter));
    assert_eq!(user.set_menu(window, None), Ok(Some(menu)));
    assert!(user.get_sub_menu(menu, 0).unwrap().is_some());
    user.set_menu(window, Some(menu)).unwrap();
    user.destroy_window(window).unwrap();
    assert_eq!(user.destroy_menu(menu), Err(Error::InvalidMenu));
    assert_eq!(user.destroy_menu(popup), Err(Error::InvalidMenu));
}

#[test]
fn malformed_nested_resources_release_allocated_menu_objects() {
    let mut broken = *MODULE;
    let flags = broken[322..]
        .iter_mut()
        .find(|byte| **byte == 0x80)
        .unwrap();
    *flags = 0;
    let malformed = Resources::parse(&broken).unwrap();
    let mut user = User::new(50, 50);
    for _ in 0..35 {
        assert_eq!(
            user.load_menu(&malformed, MENU_ID),
            Err(Error::InvalidParameter)
        );
    }
    let resources = Resources::parse(MODULE).unwrap();
    assert!(user.load_menu(&resources, MENU_ID).unwrap().is_some());
}

#[test]
fn accelerator_initializes_popup_and_rechecks_command_state_after_callback() {
    let resources = Resources::parse(MODULE).unwrap();
    let accelerators = load_accelerators(&resources, MENU_ID).unwrap().unwrap();
    let mut user = User::new(60, 50);
    let menu = user.load_menu(&resources, MENU_ID).unwrap().unwrap();
    let window = make_window(&mut user, |user, msg| {
        let window = msg.window.unwrap();
        match msg.id {
            WM_INITMENU => {
                let menu = user.get_menu(window).unwrap().unwrap();
                assert_eq!(msg.wparam, menu.raw());
                let state = user.window_data(window).unwrap();
                if state == 20 {
                    user.destroy_window(window).unwrap();
                    return 0;
                }
                if state == 10 {
                    user.enable_menu_item(
                        menu,
                        MenuSelector::Command(1),
                        MenuAvailability::Enabled,
                    )
                    .unwrap();
                }
                user.set_window_data(window, 1).unwrap();
            }
            WM_INITMENUPOPUP => {
                assert_eq!(msg.lparam, 0);
                assert_eq!(user.window_data(window), Ok(1));
                user.set_window_data(window, 2).unwrap();
            }
            WM_COMMAND => {
                assert_eq!(msg.wparam, 1);
                assert_eq!(msg.lparam, 1 << 16);
                assert_eq!(user.window_data(window), Ok(2));
                user.set_window_data(window, 3).unwrap();
            }
            _ => {}
        }
        0
    });
    user.set_menu(window, Some(menu)).unwrap();
    user.enable_menu_item(menu, MenuSelector::Command(1), MenuAvailability::Disabled)
        .unwrap();
    let input = Message::window(window, WM_CHAR, u32::from(b'c'), 0);
    assert_eq!(
        user.translate_accelerator(window, accelerators, &input, KeyModifiers::default()),
        Ok(true)
    );
    assert_eq!(user.window_data(window), Ok(2));
    user.set_window_data(window, 10).unwrap();
    assert_eq!(
        user.translate_accelerator(window, accelerators, &input, KeyModifiers::default()),
        Ok(true)
    );
    assert_eq!(user.window_data(window), Ok(3));
    user.set_window_data(window, 20).unwrap();
    assert_eq!(
        user.translate_accelerator(window, accelerators, &input, KeyModifiers::default()),
        Ok(true)
    );
    assert!(!user.is_window(window));
    assert_eq!(user.destroy_menu(menu), Err(Error::InvalidMenu));
}

#[test]
fn menu_bar_clips_and_highlights_outside_client_and_can_select_a_direct_command() {
    let mut user = User::new(120, 100);
    let class = user
        .register_class(
            b"menu bar",
            Class {
                procedure: |user, msg| {
                    if msg.id == WM_COMMAND {
                        assert_eq!(msg.lparam, 0);
                        user.set_window_data(msg.window.unwrap(), msg.wparam)
                            .unwrap();
                        0
                    } else {
                        user.def_window_proc(msg)
                    }
                },
            },
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(10, 10, 100, 90),
            title: b"Owner",
            visible: true,
        })
        .unwrap();
    let child = user
        .create_window(WindowSpec {
            class,
            parent: Some(window),
            rect: Rect::new(0, 0, 12, 8),
            title: b"Child",
            visible: true,
        })
        .unwrap();
    let menu = user.create_menu().unwrap();
    user.change_menu(
        menu,
        MenuChange::Append(make_item(MenuItemKind::Command(17), b"AB")),
    )
    .unwrap();
    user.set_menu(window, Some(menu)).unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 90, 62)));
    assert_eq!(
        user.client_to_screen(window, Point::new(0, 0)),
        Ok(Point::new(10, 28))
    );
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(10, 28, 22, 36)));
    assert_eq!(user.window_from_point(Point::new(11, 11)), Some(window));
    assert_eq!(
        user.menu_bar_item_at(window, Point::new(11, 11)),
        Ok(Some(0))
    );

    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(60, 10, 90, 25),
        title: b"Above",
        visible: true,
    })
    .unwrap();
    assert_eq!(user.menu_bar_item_at(window, Point::new(65, 12)), Ok(None));
    let untouched = ColorRef::rgb(50, 60, 70);
    let mut pixels = [untouched.raw(); 120 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let probe =
        RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(probe).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.draw_menu_bar(window, &mut gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(11, 11)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(65, 12)), Ok(untouched));
    assert_eq!(gdi.get_pixel(dc, Point::new(40, 28)), Ok(untouched));

    assert_eq!(
        user.hilite_menu_item(window, menu, MenuSelector::Command(17), true),
        Ok(true)
    );
    user.paint(window, &mut gdi, dc, |_, _, _| Ok(())).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(11, 11)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(40, 11)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(65, 12)), Ok(untouched));

    user.post_mouse(WM_LBUTTONDOWN, Point::new(11, 11), 1)
        .unwrap();
    let click = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(click.window, Some(window));
    assert_eq!((click.id, click.wparam), (WM_NCLBUTTONDOWN, HTMENU as u32));
    user.dispatch_message(click).unwrap();
    assert_eq!(user.window_data(window), Ok(17));
    user.set_menu(window, None).unwrap();
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(10, 10, 22, 18)));
}

#[test]
fn popup_covers_another_window_and_repaints_it_after_clicking_a_command() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, msg| {
        let window = msg.window.unwrap();
        match msg.id {
            WM_INITMENU => {
                assert_eq!(user.get_menu(window).unwrap().unwrap().raw(), msg.wparam);
                user.set_window_data(window, 100).unwrap();
            }
            WM_INITMENUPOPUP => {
                assert_eq!(user.window_data(window), Ok(100));
                assert_eq!(msg.lparam, 0);
                user.set_window_data(window, 200).unwrap();
            }
            WM_COMMAND => {
                assert_eq!(user.get_capture(), None);
                assert_eq!(msg.lparam, 0);
                user.set_window_data(window, msg.wparam).unwrap();
            }
            _ => return user.def_window_proc(msg),
        }
        0
    });
    let root = user
        .load_menu(&Resources::parse(MODULE).unwrap(), MENU_ID)
        .unwrap()
        .unwrap();
    user.set_menu(owner, Some(root)).unwrap();
    user.set_focus(Some(owner)).unwrap();
    let behind = user
        .create_window(WindowSpec {
            class: user.find_class(b"menu").unwrap(),
            parent: None,
            rect: Rect::new(10, 20, 200, 170),
            title: b"Covered",
            visible: true,
        })
        .unwrap();
    let sample = Point::new(60, 27);
    assert_eq!(user.window_from_point(sample), Some(behind));

    click_in_bar(&mut user, Point::new(5, 5));
    click(&mut user, WM_LBUTTONUP, Point::new(5, 5));
    let popup = user.get_capture().unwrap();
    assert_eq!(user.get_focus(), Some(owner));
    assert_eq!(user.window_data(owner), Ok(200));
    assert_eq!(user.window_from_point(sample), Some(popup));
    user.bring_window_to_top(behind).unwrap();
    assert_eq!(user.window_from_point(sample), Some(popup));

    let mut pixels = [0; 220 * 180];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(220, 180, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font =
        RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.paint(popup, &mut gdi, dc, |_, _, _| panic!("USER draws its menu"))
        .unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::WHITE));
    click(&mut user, WM_MOUSEMOVE, sample);
    user.paint(popup, &mut gdi, dc, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::BLACK));
    click(&mut user, WM_LBUTTONUP, Point::new(60, 45)); // Grayed.
    click(&mut user, WM_LBUTTONUP, Point::new(60, 63)); // Separator.
    assert_eq!(user.window_data(owner), Ok(200));
    assert_eq!(user.get_capture(), Some(popup));
    click(&mut user, WM_LBUTTONUP, Point::new(60, 81)); // Exit.
    assert_eq!(user.window_data(owner), Ok(2));
    assert!(!user.is_window(popup));
    assert_eq!(user.window_from_point(sample), Some(behind));
    user.paint(behind, &mut gdi, dc, |gdi, dc, paint| {
        gdi.pat_blt(dc, paint.rect, Rop3::WHITENESS)
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::WHITE));
}

#[test]
fn popup_releases_capture_on_keyboard_cancel_outside_click_and_owner_changes() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, msg| {
        if msg.id == WM_COMMAND {
            user.set_window_data(msg.window.unwrap(), msg.wparam)
                .unwrap();
            return 0;
        }
        user.def_window_proc(msg)
    });
    let root = user
        .load_menu(&Resources::parse(MODULE).unwrap(), MENU_ID)
        .unwrap()
        .unwrap();
    user.set_menu(owner, Some(root)).unwrap();
    user.set_focus(Some(owner)).unwrap();
    let bar = Point::new(5, 5);
    for close in [0, 1, 2, 3, 4] {
        click_in_bar(&mut user, bar);
        let popup = user.get_capture().unwrap();
        match close {
            0 => key(&mut user, 0x1b),
            1 => click(&mut user, WM_LBUTTONDOWN, Point::new(200, 120)),
            2 => {
                assert!(user.end_menu());
                assert!(!user.end_menu());
            }
            3 => {
                assert_eq!(user.set_menu(owner, None), Ok(Some(root)));
                user.set_menu(owner, Some(root)).unwrap();
            }
            _ => {
                user.enable_window(owner, false).unwrap();
                user.enable_window(owner, true).unwrap();
            }
        }
        assert_eq!(user.get_capture(), None);
        assert!(!user.is_window(popup));
        assert_eq!(user.window_data(owner), Ok(0));
    }
    click_in_bar(&mut user, bar);
    key(&mut user, 0x26); // Up wraps to Exit.
    key(&mut user, 0x0d);
    assert_eq!(user.window_data(owner), Ok(2));

    click_in_bar(&mut user, bar);
    let popup = user.get_capture().unwrap();
    user.destroy_window(owner).unwrap();
    assert!(!user.is_window(popup));
    assert_eq!(user.get_capture(), None);
}

#[test]
fn popup_rechecks_owner_and_menu_after_initialization() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, msg| {
        if msg.id == WM_INITMENUPOPUP {
            user.set_menu(msg.window.unwrap(), None).unwrap();
            return 0;
        }
        user.def_window_proc(msg)
    });
    let root = user
        .load_menu(&Resources::parse(MODULE).unwrap(), MENU_ID)
        .unwrap()
        .unwrap();
    user.set_menu(owner, Some(root)).unwrap();
    click_in_bar(&mut user, Point::new(5, 5));
    assert_eq!(user.get_menu(owner), Ok(None));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.children(WindowHandle::DESKTOP).count(), 1);
    user.destroy_menu(root).unwrap();
}

#[test]
fn system_menu_copy_is_window_owned_and_can_be_reset() {
    let mut user = User::new(220, 180);
    let window = make_window(&mut user, User::def_window_proc);
    let second = user
        .create_window(WindowSpec {
            class: user.find_class(b"menu").unwrap(),
            parent: None,
            rect: Rect::new(50, 10, 100, 60),
            title: b"second",
            visible: true,
        })
        .unwrap();
    assert_eq!(user.get_system_menu(window, false), Ok(None));
    for handle in [window, second] {
        user.set_system_menu_enabled(handle, true).unwrap();
        assert_eq!(
            user.client_to_screen(handle, Point::new(0, 0)).unwrap().y,
            user.get_window_rect(handle).unwrap().top + 18
        );
    }
    let original = user.get_system_menu(window, false).unwrap().unwrap();
    let other_copy = user.get_system_menu(second, false).unwrap().unwrap();
    assert_ne!(original, other_copy);
    assert_eq!(user.get_system_menu(window, false), Ok(Some(original)));
    assert_eq!(user.destroy_menu(original), Err(Error::InvalidParameter));
    assert_eq!(
        user.set_menu(second, Some(original)),
        Err(Error::InvalidParameter)
    );
    user.change_menu(
        original,
        MenuChange::Delete(MenuSelector::Command(SC_CLOSE)),
    )
    .unwrap();
    assert_eq!(
        user.menu_item(other_copy, MenuSelector::Position(4))
            .unwrap()
            .kind,
        MenuItemKind::Command(SC_CLOSE)
    );

    assert_eq!(user.get_system_menu(window, true), Ok(None));
    assert_eq!(
        user.menu_item(original, MenuSelector::Position(0)),
        Err(Error::InvalidMenu)
    );
    let restored = user.get_system_menu(window, false).unwrap().unwrap();
    assert_ne!(original, restored);
    for (index, (command, label)) in [
        (SC_SIZE, &b"Size"[..]),
        (SC_MOVE, &b"Move"[..]),
        (SC_ICON, &b"Icon"[..]),
        (SC_ZOOM, &b"Zoom"[..]),
        (SC_CLOSE, &b"Close"[..]),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            user.menu_item(restored, MenuSelector::Position(index as u32)),
            Ok(make_item(MenuItemKind::Command(command), label))
        );
    }
    user.set_system_menu_enabled(window, false).unwrap();
    assert_eq!(
        user.menu_item(restored, MenuSelector::Position(0)),
        Err(Error::InvalidMenu)
    );
    assert_eq!(
        user.client_to_screen(window, Point::new(0, 0)),
        Ok(Point::new(0, 0))
    );
    user.destroy_window(second).unwrap();
    assert_eq!(
        user.menu_item(other_copy, MenuSelector::Position(0)),
        Err(Error::InvalidMenu)
    );
}

#[test]
fn system_box_routes_selection_through_the_owner_before_default_close() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        let window = message.window.unwrap();
        match message.id {
            WM_SYSCOMMAND if message.wparam == SC_MOUSEMENU => {
                user.set_window_data(window, 1).unwrap();
            }
            WM_INITMENU => {
                assert_eq!(user.window_data(window), Ok(1));
                let menu = user.get_system_menu(window, false).unwrap().unwrap();
                assert_eq!(message.wparam, menu.raw());
                user.set_window_data(window, 2).unwrap();
            }
            WM_INITMENUPOPUP => {
                assert_eq!(user.window_data(window), Ok(2));
                assert_eq!(message.lparam, 1 << 16);
                user.set_window_data(window, 3).unwrap();
            }
            WM_SYSCOMMAND if message.wparam == SC_CLOSE => {
                assert_eq!(user.get_capture(), None);
                assert_eq!(user.window_data(window), Ok(3));
                assert_eq!(message.lparam, 0);
                user.set_window_data(window, 4).unwrap();
                return user.send_message(window, WM_CLOSE, 0, 0).unwrap();
            }
            WM_CLOSE => {
                assert_eq!(user.window_data(window), Ok(4));
            }
            other => assert_ne!(other, WM_COMMAND),
        }
        user.def_window_proc(message)
    });
    user.set_system_menu_enabled(owner, true).unwrap();
    let app_menu = user.create_menu().unwrap();
    user.change_menu(
        app_menu,
        MenuChange::Append(make_item(MenuItemKind::Command(99), b"A")),
    )
    .unwrap();
    user.set_menu(owner, Some(app_menu)).unwrap();
    assert_eq!(user.menu_bar_item_at(owner, Point::new(3, 5)), Ok(None));
    assert_eq!(user.menu_bar_item_at(owner, Point::new(23, 5)), Ok(Some(0)));
    click_in_bar(&mut user, Point::new(3, 5));
    let popup = user.get_capture().unwrap();
    assert_eq!(user.window_data(owner), Ok(3));
    let system = user.get_system_menu(owner, false).unwrap().unwrap();
    let close = MenuSelector::Command(SC_CLOSE);
    user.enable_menu_item(system, close, MenuAvailability::Grayed)
        .unwrap();
    click(&mut user, WM_LBUTTONUP, Point::new(3, 94));
    assert_eq!(user.get_capture(), Some(popup));
    user.enable_menu_item(system, close, MenuAvailability::Enabled)
        .unwrap();
    click(&mut user, WM_LBUTTONUP, Point::new(3, 94));
    assert_eq!(user.get_capture(), None);
    assert!(!user.is_window(popup));
    assert!(!user.is_window(owner));
    assert_eq!(
        user.menu_item(system, MenuSelector::Position(0)),
        Err(Error::InvalidMenu)
    );
}

fn click_in_bar(user: &mut User, point: Point) {
    user.post_mouse(WM_LBUTTONDOWN, point, MK_LBUTTON).unwrap();
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(message.id, WM_NCLBUTTONDOWN);
    assert!(matches!(message.wparam as i32, HTMENU | HTSYSMENU));
    user.dispatch_message(message).unwrap();
}

fn click(user: &mut User, id: u32, point: Point) {
    user.post_mouse(id, point, u32::from(id == WM_LBUTTONDOWN))
        .unwrap();
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(message.id, id);
    user.dispatch_message(message).unwrap();
}

fn key(user: &mut User, key: u32) {
    user.post_key(key, true).unwrap();
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(message.id, WM_KEYDOWN);
    user.dispatch_message(message).unwrap();
}
