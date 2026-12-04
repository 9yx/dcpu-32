use dcpu32_win_user::{
    Class, ClassHandle, ClassSelector, Error, MessageFilter, OemLeadBytes, Point, Rect, User, WindowHandle, WindowSpec,
    WindowTextHandlers, WM_NCCALCSIZE, WM_USER, WS_BORDER,
};

#[test]
fn client_calculation_updates_children_and_clips_the_default_frame() {
    use dcpu32_gdi::{ColorRef, Gdi};
    let mut user = User::new(80, 60);
    let class = user.register_class(b"client geometry", Class { procedure: |user, message| {
        if message.id != WM_NCCALCSIZE {
            return user.def_window_proc(message);
        }
        assert_eq!((message.wparam, message.lparam), (0, 0));
        let window = message.window.unwrap();
        let outer = user.non_client_calc_rect(window).unwrap();
        assert_eq!(outer, user.get_window_rect(window).unwrap());
        assert_eq!(user.move_window(window, outer), Err(Error::Graphics(dcpu32_gdi::Error::InUse)));
        let invalid = Rect::new(outer.left - 1, outer.top, outer.right, outer.bottom);
        assert_eq!(user.set_non_client_calc_rect(window, invalid), Err(Error::InvalidParameter));
        user.def_window_proc(message);
        let default = user.non_client_calc_rect(window).unwrap();
        let client = if user.window_data(window) == Ok(1) { outer } else {
            Rect::new(default.left + 3, default.top + 5, default.right, default.bottom)
        };
        user.set_non_client_calc_rect(window, client).unwrap();
        0x7fff
    }}).unwrap();
    let owner = user.create_window_with_frame(WindowSpec {
        class, parent: None, rect: Rect::new(10, 10, 50, 45), title: b"", visible: true,
    }, WS_BORDER).unwrap();
    let child_class = user.register_class(b"child", Class { procedure: User::def_window_proc }).unwrap();
    let child = add_window(&mut user, child_class, Some(owner), Rect::new(1, 2, 5, 6), b"");
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 35, 28)));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(15, 18, 19, 22)));
    assert_eq!(user.non_client_calc_rect(owner), Err(Error::InvalidParameter));

    user.move_window(owner, Rect::new(70_000, 90_000, 70_080, 90_060)).unwrap();
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 75, 53)));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(70_005, 90_008, 70_009, 90_012)));
    user.move_window(owner, Rect::new(10, 10, 50, 45)).unwrap();
    user.set_window_data(owner, 1).unwrap();
    let mut pixels = [ColorRef::WHITE.raw(); 80 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 40, 35)));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(11, 12, 15, 16)));
    assert_eq!(gdi.get_pixel(dc, Point::new(10, 10)), Ok(ColorRef::WHITE));
}

#[test]
fn move_window_on_display_preserves_clean_child_pixels_and_repaints_exposure() {
    use dcpu32_gdi::{ColorRef, Gdi};

    let mut user = User::new(100, 100);
    let base = user.register_class(b"Base", Class { procedure: User::def_window_proc }).unwrap();
    let client = user.register_class(b"Client", Class { procedure: |user, message| {
        if message.id != WM_NCCALCSIZE {
            return user.def_window_proc(message);
        }
        let window = message.window.unwrap();
        let mut rect = user.non_client_calc_rect(window).unwrap();
        assert_eq!(user.get_window_rect(window), Ok(rect));
        rect.left += 2;
        rect.top += 1;
        user.set_non_client_calc_rect(window, rect).unwrap();
        if user.window_data(window) == Ok(1) {
            user.invalidate_rect(window, Some(Rect::new(3, 5, 4, 6)), false).unwrap();
        }
        0
    }}).unwrap();
    let parent = add_window(&mut user, base, None, Rect::new(10, 12, 80, 74), b"");
    let child = add_window(&mut user, client, Some(parent), Rect::new(4, 6, 24, 26), b"");
    add_window(&mut user, base, Some(parent), Rect::new(12, 9, 16, 14), b"");

    let mut pixels = [0; 100 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(100, 100, &mut pixels).unwrap();
    let display = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(display, bitmap).unwrap();
    for physical in [Point::new(19, 22), Point::new(19, 24), Point::new(24, 23)] {
        gdi.set_pixel(display, physical, ColorRef::WHITE).unwrap();
    }
    user.validate_rect(parent, None).unwrap();
    user.validate_rect(child, None).unwrap();
    user.set_window_data(child, 1).unwrap();
    user.move_window_on_display(child, Rect::new(10, 16, 33, 36), &mut gdi, display).unwrap();
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(20, 28, 43, 48)));
    let clean = Point::new(25, 32);
    let invalidated = Point::new(25, 34);
    let covered_before = Point::new(30, 33);
    assert_eq!(gdi.get_pixel(display, clean), Ok(ColorRef::WHITE));
    for point in [invalidated, covered_before] {
        assert_eq!(gdi.get_pixel(display, point), Ok(ColorRef::BLACK));
    }
    assert!(user.get_update_rect(parent).unwrap().unwrap().contains(Point::new(8, 10)));
    user.paint(child, &mut gdi, display, |_, _, paint| {
        assert!(!paint.visible_region().contains(clean));
        assert!(paint.visible_region().contains(invalidated));
        assert!(paint.visible_region().contains(covered_before));
        Ok(())
    }).unwrap();
}

#[test]
fn client_calculation_rolls_back_if_the_new_origin_overflows_a_child() {
    let mut user = User::new(80, 60);
    let class = user.register_class(b"client overflow", Class { procedure: |user, message| {
        if message.id == WM_NCCALCSIZE {
            let window = message.window.unwrap();
            if user.window_data(window) == Ok(1) {
                let mut client = user.non_client_calc_rect(window).unwrap();
                client.top += 20;
                user.set_non_client_calc_rect(window, client).unwrap();
                return 0;
            }
        }
        user.def_window_proc(message)
    }}).unwrap();
    let owner = add_window(&mut user, class, None, Rect::new(0, i32::MAX - 100, 40, i32::MAX), b"");
    let child_class = user.register_class(b"overflow child", Class { procedure: User::def_window_proc }).unwrap();
    let child = add_window(&mut user, child_class, Some(owner), Rect::new(0, 75, 4, 95), b"");
    let original = user.get_window_rect(child).unwrap();
    let mut gdi = dcpu32_gdi::Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    user.set_window_data(owner, 1).unwrap();
    assert_eq!(user.draw_menu_bar(owner, &mut gdi, dc), Err(Error::InvalidParameter));
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 40, 100)));
    assert_eq!(user.get_window_rect(child), Ok(original));
    user.destroy_window(child).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 40, 80)));
}

fn add_window(
    user: &mut User,
    class: ClassHandle,
    parent: Option<WindowHandle>,
    rect: Rect,
    title: &[u8],
) -> WindowHandle {
    user.create_window(WindowSpec {
        class,
        parent,
        rect,
        title,
        visible: true,
    })
    .unwrap()
}

#[test]
fn enabled_query_reads_the_window_flag_while_input_checks_its_ancestors() {
    let mut user = User::new(80, 60);
    let class = user.register_class(b"Enabled", Class { procedure: |user, message| {
        if matches!(message.id, dcpu32_win_user::WM_DESTROY | dcpu32_win_user::WM_NCDESTROY) {
            assert!(user.is_window_enabled(message.window.unwrap()));
        }
        user.def_window_proc(message)
    }}).unwrap();
    let parent = add_window(&mut user, class, None, Rect::new(0, 0, 40, 40), b"");
    let child = add_window(&mut user, class, Some(parent), Rect::new(1, 1, 9, 9), b"");
    assert_eq!(user.set_focus(Some(child)), Ok(None));

    assert_eq!(user.enable_window(parent, false), Ok(true));
    assert!(!user.is_window_enabled(parent));
    assert!(user.is_window_enabled(child));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.set_focus(Some(child)), Err(Error::InvalidWindow));

    assert_eq!(user.enable_window(child, false), Ok(true));
    assert_eq!(user.enable_window(parent, true), Ok(false));
    assert!(!user.is_window_enabled(child));
    assert_eq!(user.set_focus(Some(child)), Err(Error::InvalidWindow));
    assert_eq!(user.enable_window(child, true), Ok(false));
    assert_eq!(user.set_focus(Some(child)), Ok(None));
    user.destroy_window(child).unwrap();
    assert!(!user.is_window_enabled(child));
}

#[test]
fn top_level_queries_group_popups_and_keep_an_enumeration_snapshot() {
    let mut user = User::new(100, 100);
    let class = user
        .register_class(
            b"Panel",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let rect = Rect::new(0, 0, 50, 40);
    let back = add_window(&mut user, class, None, rect, b"\xc9toile");
    let front = add_window(&mut user, class, None, rect, b"Front");
    let child = add_window(&mut user, class, Some(front), rect, b"Child");
    let popup = |title: &'static [u8], visible| WindowSpec {
        class,
        parent: None,
        rect,
        title,
        visible,
    };
    let hidden = user
        .create_popup_window(popup(b"Hidden popup", false), Some(front))
        .unwrap();
    assert!(!user.any_popup());
    let shown = user
        .create_popup_window(popup(b"Visible popup", true), Some(back))
        .unwrap();
    assert!(user.any_popup());
    assert_eq!(user.get_window_owner(shown), Ok(Some(back)));
    assert_eq!(user.get_parent(shown), Ok(Some(back)));
    assert_eq!(user.get_window_word(shown, dcpu32_win_user::GWW_HWNDPARENT), Ok(back.raw()));
    assert!(!user.is_child(back, shown));
    assert!(!user.is_child(WindowHandle::DESKTOP, back));
    assert_eq!(user.set_dialog_navigation(shown, true, true), Err(Error::InvalidWindow));
    assert_eq!(
        user.find_window(Some(b"panel"), Some(b"\xe9TOILE")),
        Some(back)
    );
    assert_eq!(user.find_window(None, Some(b"Hidden popup")), Some(hidden));
    assert_eq!(user.find_window(None, Some(b"Child")), None);
    assert_eq!(user.find_window(Some(b"missing"), None), Some(front));
    assert_eq!(user.find_window(Some(b"missing"), Some(b"Hidden popup")), Some(hidden));
    assert_eq!(user.find_window(Some(b"missing"), Some(b"Child")), None);
    assert_eq!(user.find_window(Some(b"EDIT"), None), None);
    assert_eq!(user.find_window(Some(b"#65539"), None), None);
    assert_eq!(user.find_window_by_class(Some(ClassSelector::IntegerAtom(3)), None), None);
    assert_eq!(user.find_window(None, None), Some(front));

    let parameter = i32::MIN + 0x10203;
    let mut visited = Vec::new();
    assert!(user.enum_windows(parameter, |_, handle, passed| {
        assert_eq!(passed, parameter);
        visited.push(handle);
        true
    }));
    assert_eq!(visited, [front, back, shown, hidden]);

    visited.clear();
    let mut replacement = None;
    assert!(user.enum_windows(parameter, |user, handle, _| {
        visited.push(handle);
        if handle == front {
            user.destroy_window(back).unwrap();
            replacement = Some(add_window(user, class, None, rect, b"Added later"));
        }
        true
    }));
    assert_eq!(visited, [front, hidden]);
    assert!(user.is_window(child));
    assert!(!user.is_window(shown));
    assert!(!user.any_popup());
    assert_eq!(user.find_window(None, Some(b"Added later")), replacement);
    user.show_window(hidden, true).unwrap();
    assert!(user.any_popup());
    user.show_window(hidden, false).unwrap();
    let ownerless = user.create_popup_window(popup(b"Ownerless", true), None).unwrap();
    assert!(user.any_popup());
    user.destroy_window(ownerless).unwrap();
    assert!(!user.any_popup());
}

#[test]
fn find_window_reads_the_current_window_text_on_each_search() {
    let mut user = User::new(100, 100);
    let class = user.register_class(b"Panel", Class { procedure: User::def_window_proc }).unwrap();
    user.set_class_text_handlers(class, WindowTextHandlers {
        read: Some(|user, window| match user.window_data(window)? {
            0 => Ok(b""),
            1 => Ok(b"Dynamic title"),
            2 => Ok(b"Changed title"),
            _ => Err(Error::InvalidParameter),
        }),
        write: None,
    }).unwrap();
    let window = add_window(&mut user, class, None, Rect::new(0, 0, 50, 40), b"Stored title");

    assert_eq!(user.find_window(Some(b"panel"), Some(b"")), Some(window));
    assert_eq!(user.find_window(None, Some(b"Stored title")), None);
    user.set_window_data(window, 1).unwrap();
    assert_eq!(user.find_window(Some(b"PANEL"), Some(b"dYNAMIC TITLE")), Some(window));
    user.set_window_data(window, 2).unwrap();
    assert_eq!(user.find_window(None, Some(b"Dynamic title")), None);
    assert_eq!(user.find_window(None, Some(b"Changed title")), Some(window));
    user.set_window_data(window, 3).unwrap();
    assert_eq!(user.find_window(None, Some(b"")), None);
    assert_eq!(user.find_window(None, None), Some(window));
}

#[test]
fn find_window_compares_default_titles_past_the_published_caption() {
    let mut user = User::new(100, 100);
    let class = user.register_class(b"Long caption", Class { procedure: User::def_window_proc }).unwrap();
    let mut caption = [b'A'; 127];
    caption[126] = b'Z';
    let window = add_window(&mut user, class, None, Rect::new(0, 0, 20, 20), &caption);
    assert_eq!(user.find_window(None, Some(&caption)), Some(window));
    assert_eq!(user.find_window(None, Some(&caption[..96])), None);
    assert_eq!(user.set_window_text(window, &[b'A'; 254]), Ok(()));
    assert_eq!(user.get_window_text(window).unwrap().len(), 254);
    assert_eq!(user.find_window(None, Some(&[b'A'; 254])), None);
}

#[test]
fn find_window_keeps_a_property_atom_until_its_last_owner_releases_it() {
    use dcpu32_win_user::PropertyKey::Name;
    let mut user = User::new(100, 100);
    let class = user.register_class(b"Panel", Class { procedure: User::def_window_proc }).unwrap();
    let rect = Rect::new(0, 0, 20, 20);
    let first = add_window(&mut user, class, None, rect, b"First");
    let second = add_window(&mut user, class, None, rect, b"Second");
    let query = Some(b"n\xe0me".as_slice());
    assert_eq!(user.find_window(query, Some(b"First")), Some(first));
    user.set_prop(first, Name(b"N\xc0ME"), 0).unwrap();
    user.set_prop(second, Name(b"n\xe0me"), 1).unwrap();
    user.set_prop(first, Name(b"n\xe0me"), 2).unwrap();
    assert_eq!(user.find_window(query, Some(b"First")), None);
    assert_eq!(user.remove_prop(first, Name(b"N\xc0ME")), Ok(Some(2)));
    assert_eq!(user.find_window(query, Some(b"First")), None);
    user.destroy_window(second).unwrap();
    assert_eq!(user.find_window(query, Some(b"First")), Some(first));
}

#[test]
fn find_window_resolves_integer_class_atoms_and_oem_title_limits() {
    let mut user = User::new(100, 100);
    let definition = Class { procedure: User::def_window_proc };
    let class = user.register_class(b"#65538", definition).unwrap();
    assert_eq!(user.find_class(b"#0002"), Some(class));
    assert_eq!(user.register_class_by_selector(ClassSelector::IntegerAtom(2), definition), Err(Error::NameInUse));
    assert_eq!(user.register_class_by_selector(ClassSelector::IntegerAtom(0xc000), definition), Err(Error::InvalidParameter));
    assert_eq!(user.register_class(b"#65536", definition), Err(Error::InvalidParameter));
    let highest = user.register_class_by_selector(ClassSelector::IntegerAtom(0xbfff), definition).unwrap();
    assert_eq!(user.find_class(b"#49151"), Some(highest));
    let numeric_window = add_window(&mut user, highest, None, Rect::new(0, 0, 50, 40), b"");
    let mut name = [0xaa; 8];
    assert_eq!(user.get_class_name_into(numeric_window, &mut name[..4]), Ok(3));
    assert_eq!(&name, b"#51\0\xaa\xaa\xaa\xaa");
    assert_eq!(user.get_class_name_into(numeric_window, &mut name), Ok(6));
    assert_eq!(&name, b"#49151\0\xaa");
    assert_eq!(user.get_class_name_into(numeric_window, &mut name[..1]), Ok(0));
    assert_eq!(name[0], 0);
    assert_eq!(user.get_class_name_into(numeric_window, &mut []), Ok(0));
    user.destroy_window(numeric_window).unwrap();
    user.set_class_text_handlers(class, WindowTextHandlers {
        read: Some(|user, window| match user.window_data(window)? {
            0 => Ok(&[b'A'; 126]),
            1 => Ok(&[b'A'; 127]),
            _ => Ok(&[b'A'; 128]),
        }),
        write: None,
    }).unwrap();
    let window = add_window(&mut user, class, None, Rect::new(0, 0, 50, 40), b"Stored");
    assert_eq!(user.get_class_name(window), Ok(&b"#2"[..]));
    let selector = Some(ClassSelector::IntegerAtom(2));
    for name in [b"#".as_slice(), b"#0", b"#49152", b"#65536"] {
        assert_eq!(user.find_window(Some(name), Some(&[b'a'; 126])), Some(window));
    }
    assert_eq!(user.find_window_by_class(selector, Some(&[b'a'; 126])), Some(window));
    assert_eq!(user.find_window_by_class(Some(ClassSelector::IntegerAtom(0)), Some(&[b'a'; 126])), Some(window));
    assert_eq!(user.find_window_by_class(selector, Some(&[b'a'; 127])), None);
    user.set_window_data(window, 1).unwrap();
    assert_eq!(user.find_window(Some(b"#65538"), Some(&[b'a'; 128])), Some(window));
    assert_eq!(user.find_window_by_class(selector, Some(&[b'a'; 255])), Some(window));
    user.set_window_data(window, 2).unwrap();
    assert_eq!(user.find_window_by_class(selector, Some(&[b'a'; 128])), None);
}

#[test]
fn keyboard_lead_ranges_drive_the_queries_and_preserve_double_byte_caption_units() {
    let mut user = User::new(100, 100);
    assert!(!user.sys_has_kanji());
    assert!((0..=255).all(|byte| !user.is_two_byte_char_prefix(byte)));
    let class = user.register_class(b"Panel", Class { procedure: User::def_window_proc }).unwrap();
    let window = add_window(&mut user, class, None, Rect::new(0, 0, 50, 40), b"X\x81AZ");
    assert_eq!(user.find_window(None, Some(b"x\x81az")), Some(window));

    user.set_oem_lead_bytes(OemLeadBytes::new([0x90, 0x9f], [0x81, 0x83]));
    assert!(user.sys_has_kanji());
    for byte in 0..=255 {
        assert_eq!(user.is_two_byte_char_prefix(byte), (0x81..=0x9f).contains(&byte));
    }
    assert!(user.is_two_byte_char_prefix(0x1234_0081));
    assert_eq!(user.find_window(None, Some(b"x\x81Az")), Some(window));
    assert_eq!(user.find_window(None, Some(b"x\x81az")), None);

    user.set_window_text(window, b"\x84A").unwrap();
    assert!(user.is_two_byte_char_prefix(0x84));
    assert_eq!(user.find_window(None, Some(b"\x84a")), Some(window));
    user.set_oem_lead_bytes(OemLeadBytes::SINGLE_BYTE);
    assert!(!user.sys_has_kanji());
    assert!(!user.is_two_byte_char_prefix(0x84));
}

#[test]
fn send_message_broadcast_uses_the_top_level_snapshot_and_ignores_replies() {
    const PROBE: u32 = WM_USER + 0x1234_5678;
    const SEQUENCE: dcpu32_win_user::PropertyKey = dcpu32_win_user::PropertyKey::Name(b"Broadcast sequence");
    const RECT: Rect = Rect::new(0, 0, 65, 50);
    let mut user = User::new(480, 300);
    assert_eq!(
        user.send_message(WindowHandle::BROADCAST, PROBE, 0, 0),
        Ok(1)
    );

    let class = user
        .register_class(
            b"Broadcast",
            Class {
                procedure: |user, message| {
                    if message.id != PROBE {
                        return user.def_window_proc(message);
                    }
                    assert_eq!(message.wparam, 0xfedc_ba98);
                    assert_eq!(message.lparam, -0x1234_5678);
                    let sequence = user.get_prop(WindowHandle::DESKTOP, SEQUENCE).unwrap().unwrap_or(0) + 1;
                    user.set_prop(WindowHandle::DESKTOP, SEQUENCE, sequence).unwrap();
                    user.set_window_data(message.window.unwrap(), sequence).unwrap();
                    if sequence == 1 {
                        let removed = user.find_window(None, Some(b"Removed")).unwrap();
                        user.destroy_window(removed).unwrap();
                        let class = user.find_class(b"Broadcast").unwrap();
                        add_window(user, class, None, RECT, b"Added");
                        return 0;
                    }
                    -42
                },
            },
        )
        .unwrap();
    let removed = add_window(&mut user, class, None, RECT, b"Removed");
    let iconic = add_window(&mut user, class, None, RECT, b"Iconic");
    assert_eq!(user.close_window(iconic), Ok(true));
    let front = add_window(&mut user, class, None, RECT, b"Front");
    let child = add_window(&mut user, class, Some(front), RECT, b"Child");
    let popup = |title: &'static [u8], visible| WindowSpec {
        class,
        parent: None,
        rect: RECT,
        title,
        visible,
    };
    let shown = user
        .create_popup_window(popup(b"Shown", true), Some(front))
        .unwrap();
    let hidden = user
        .create_popup_window(popup(b"Hidden", false), Some(front))
        .unwrap();
    user.enable_window(hidden, false).unwrap();

    assert_eq!(
        user.send_message(WindowHandle::BROADCAST, PROBE, 0xfedc_ba98, -0x1234_5678),
        Ok(1)
    );
    for (index, window) in [front, iconic, shown, hidden].into_iter().enumerate() {
        assert_eq!(user.window_data(window), Ok(index as u32 + 1));
    }
    assert!(!user.is_window(removed));
    assert!(user.send_broadcast_to_window(removed, PROBE, 0xfedc_ba98, -0x1234_5678));
    let added = user.find_window(None, Some(b"Added")).unwrap();
    assert_eq!(user.window_data(added), Ok(0));
    assert_eq!(user.window_data(child), Ok(0));
    assert_eq!(user.get_prop(WindowHandle::DESKTOP, SEQUENCE), Ok(Some(4)));
    assert!(user
        .peek_message(
            MessageFilter {
                window: None,
                range: Some((PROBE, PROBE)),
            },
            false,
        )
        .is_none());
}

#[test]
fn non_client_lifecycle_uses_scoped_creation_inputs_and_oem_teardown_order() {
    use dcpu32_win_user::{WM_CREATE, WM_DESTROY, WM_NCCREATE, WM_NCDESTROY};
    use std::cell::RefCell;

    thread_local! {
        static EVENTS: RefCell<Vec<(WindowHandle, u32)>> = const { RefCell::new(Vec::new()) };
    }

    let mut user = User::new(100, 100);
    let class = user.register_class(b"Lifecycle", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        if matches!(message.id, WM_NCCREATE | WM_CREATE | WM_DESTROY | WM_NCDESTROY) {
            EVENTS.with_borrow_mut(|events| events.push((window, message.id)));
            assert_eq!((message.wparam, message.lparam), (0, 0));
        }
        if matches!(message.id, WM_NCCREATE | WM_CREATE) {
            let creation = user.window_creation(window).unwrap();
            assert!(!user.is_window_visible(window));
            if creation.spec.title == b"Denied" {
                assert_eq!(message.id, WM_NCCREATE);
                return 0;
            }
            if creation.spec.title == b"Parent" {
                assert!(creation.spec.visible);
                assert_eq!(creation.frame_style, WS_BORDER);
                if message.id == WM_NCCREATE {
                    let class = creation.spec.class;
                    add_window(user, class, Some(window), Rect::new(1, 2, 8, 10), b"Child");
                    assert_eq!(user.window_creation(window).unwrap().spec.title, b"Parent");
                    user.set_window_text(window, b"Renamed").unwrap();
                } else {
                    assert_eq!(user.get_window_text(window), Ok(&b"Renamed"[..]));
                }
            }
        }
        user.def_window_proc(message)
    }}).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 40, 35), title: b"Denied", visible: true,
    };
    assert_eq!(user.create_window(spec), Err(Error::InvalidParameter));
    EVENTS.with_borrow_mut(|events| {
        assert_eq!(events.as_slice(), &[(events[0].0, WM_NCCREATE), (events[0].0, WM_NCDESTROY)]);
        assert!(!user.is_window(events[0].0));
        events.clear();
    });

    let parent = user.create_window_with_frame(WindowSpec { title: b"Parent", ..spec }, WS_BORDER).unwrap();
    let child = user.children(parent).next().unwrap();
    let popup = user.create_popup_window(WindowSpec { title: b"Popup", ..spec }, Some(parent)).unwrap();
    assert!(matches!(user.window_creation(parent), Err(Error::InvalidParameter)));
    EVENTS.with_borrow_mut(|events| {
        assert_eq!(events.as_slice(), &[
            (parent, WM_NCCREATE), (child, WM_NCCREATE), (child, WM_CREATE), (parent, WM_CREATE),
            (popup, WM_NCCREATE), (popup, WM_CREATE),
        ]);
        events.clear();
    });
    user.destroy_window(parent).unwrap();
    EVENTS.with_borrow(|events| assert_eq!(events.as_slice(), &[
        (popup, WM_DESTROY), (popup, WM_NCDESTROY),
        (parent, WM_DESTROY), (parent, WM_NCDESTROY),
        (child, WM_DESTROY), (child, WM_NCDESTROY),
    ]));
}

#[test]
fn session_publication_retries_and_excludes_rejected_creation() {
    use dcpu32_win_user::{Error, SessionTopLevelWindow, SessionWindow, WindowSession, WM_CREATE, WM_ENABLE, WM_NCCREATE};
    use std::{cell::RefCell, vec::Vec};
    use dcpu32_win_user::PropertyKey::Name;

    struct Session {
        process: u32,
        next: u32,
        fail_once: bool,
        snapshots: Vec<Vec<SessionTopLevelWindow>>,
        releases: Vec<SessionWindow>,
        raises: Vec<SessionWindow>,
        reject_raise: bool,
        reject_parent: bool,
        property_atoms: Vec<(SessionWindow, Vec<u8>)>,
    }
    thread_local! {
        static SESSION: RefCell<Session> = const { RefCell::new(Session {
            process: 10, next: 1, fail_once: true, snapshots: Vec::new(), releases: Vec::new(),
            raises: Vec::new(), reject_raise: false, reject_parent: false, property_atoms: Vec::new(),
        }) };
    }
    let mut user = User::new(100, 100).with_window_session(WindowSession {
        process: || SESSION.with_borrow(|state| Ok(state.process)),
        acquire: |previous| SESSION.with_borrow_mut(|state| {
            if let Some(window) = previous.filter(|window| window.process == state.process) {
                return Ok(window);
            }
            let window = SessionWindow { id: state.next, process: state.process };
            state.next += 1;
            Ok(window)
        }),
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
        publish_structural_parent: |_, _| SESSION.with_borrow(|state| {
            if state.reject_parent { Err(Error::WindowSession(5)) } else { Ok(()) }
        }),
        raise_child: |window| SESSION.with_borrow_mut(|state| {
            if state.reject_raise {
                return Err(Error::WindowSession(5));
            }
            state.raises.push(window);
            Ok(())
        }),
        publish_client_bounds: |_| Ok(()),
        publish_child_pointer_bounds: |_| Ok(()),
        update_property_atom: |owner, name, add| {
            assert!(add);
            SESSION.with_borrow_mut(|state| state.property_atoms.push((owner, name.to_vec())));
            Ok(())
        },
        publish_classes: |_| Ok(0),
        publish_top_level: |snapshot| SESSION.with_borrow_mut(|state| {
            if core::mem::take(&mut state.fail_once) {
                return Err(Error::WindowSession(5));
            }
            state.snapshots.push(snapshot.to_vec());
            Ok(())
        }),
        send_size_box_command: |_, _, _, _, _| Err(Error::Unsupported),
        send_broadcast: |_, _, _, _| Err(Error::Unsupported),
        prepare_release: |_, _, _| Ok(()),
        release: |release, identity| {
            SESSION.with_borrow_mut(|state| {
                state.releases.push(identity);
                if identity.process == 10 && matches!(identity.id, 2 | 3) {
                    assert!(state.property_atoms.iter().any(|(owner, _)| *owner == identity));
                }
                state.property_atoms.retain(|(owner, _)| *owner != identity);
            });
            if let Some(release) = release {
                release.commit();
            }
            Ok(())
        },
    });
    let class = user.register_class(b"Session", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        if message.id == dcpu32_win_user::WM_ACTIVATEAPP {
            assert_eq!(message.wparam, u32::from(message.lparam as u32 == 0xdead_beef));
            user.set_window_data(window, message.lparam as u32).unwrap();
            return 0;
        }
        if message.id == WM_CREATE && user.find_window(None, Some(b"Rejected")) == Some(window) {
            user.bring_window_to_top(window).unwrap();
            user.set_prop(window, Name(b"create atom"), 1).unwrap();
            assert!(user.has_property_atom(b"create atom"));
            return -1;
        }
        if matches!(message.id, WM_NCCREATE | WM_CREATE)
            && user.window_creation(window).unwrap().spec.title == b"EarlyRejected"
        {
            assert_eq!(message.id, WM_NCCREATE);
            user.bring_window_to_top(window).unwrap();
            user.set_prop(window, Name(b"nonclient atom"), 1).unwrap();
            assert!(user.has_property_atom(b"nonclient atom"));
            return 0;
        }
        user.def_window_proc(message)
    }}).unwrap();
    let rect = Rect::new(0, 0, 45, 50);
    let parent = add_window(&mut user, class, None, rect, b"Parent");
    SESSION.with_borrow(|state| assert!(state.snapshots.is_empty()));
    user.sync_session_top_level().unwrap();

    let child = add_window(&mut user, class, Some(parent), rect, b"Child");
    assert_eq!(user.create_window(WindowSpec {
        class, parent: None, rect, title: b"Rejected", visible: true,
    }), Err(Error::InvalidParameter));
    assert_eq!(user.create_window(WindowSpec {
        class, parent: None, rect, title: b"EarlyRejected", visible: true,
    }), Err(Error::InvalidParameter));
    assert!(!user.has_property_atom(b"create atom"));
    assert!(!user.has_property_atom(b"nonclient atom"));
    SESSION.with_borrow(|state| assert!(state.property_atoms.is_empty()));
    let initial = user.session_window(parent).unwrap();
    for (old, new, expected) in [(0xdead_beef, 10, 0xdead_beef), (10, 20, 20), (22, 30, 30)] {
        assert_eq!(user.notify_app_activation(parent, old, new), Ok(true));
        assert_eq!(user.window_data(parent), Ok(expected));
    }
    let paint = dcpu32_win_user::MessageFilter {
        window: Some(parent), range: Some((dcpu32_win_user::WM_PAINT, dcpu32_win_user::WM_PAINT)),
    };
    user.invalidate_rect(parent, None, false).unwrap();
    assert_eq!(user.peek_message(paint, true).unwrap().window, Some(parent));
    SESSION.with_borrow_mut(|state| {
        // The publisher must not allocate the desktop before its first recipient.
        assert_eq!(initial.id, 1);
        assert_eq!(state.snapshots.len(), 1);
        assert_eq!(state.snapshots[0].len(), 1);
        assert_eq!(state.snapshots[0][0].id, initial.id);
        assert_eq!(state.releases.as_slice(), &[
            SessionWindow { id: 2, process: 10 }, SessionWindow { id: 3, process: 10 },
        ]);
        state.process = 20;
    });

    assert!(user.peek_message(paint, true).is_none());
    user.sync_session_top_level().unwrap();
    assert_eq!(user.peek_message(paint, true).unwrap().window, Some(parent));
    let replacement = user.session_window(parent).unwrap();
    assert_ne!(replacement, initial);
    SESSION.with_borrow(|state| {
        assert_eq!(state.snapshots.len(), 2);
        assert_eq!(state.snapshots[1].len(), 1);
        assert_eq!(state.snapshots[1][0].id, replacement.id);
    });
    assert_eq!(user.send_message(WindowHandle::BROADCAST, WM_USER, 0, 0), Err(Error::Unsupported));
    assert_eq!(user.send_message(WindowHandle::BROADCAST, WM_ENABLE, 0, 0), Ok(1));

    SESSION.with_borrow_mut(|state| state.fail_once = true);
    user.bring_window_to_top(parent).unwrap();
    SESSION.with_borrow(|state| assert_eq!(state.snapshots.len(), 2));
    user.sync_session_top_level().unwrap();
    user.sync_session_top_level().unwrap();
    SESSION.with_borrow(|state| {
        assert_eq!(state.snapshots.len(), 3);
        assert!(state.snapshots[2][0].raise);
    });

    let front = add_window(&mut user, class, Some(parent), rect, b"Front child");
    let identity = user.session_window(child).unwrap();
    SESSION.with_borrow_mut(|state| state.reject_raise = true);
    assert_eq!(user.bring_window_to_top(child), Err(Error::WindowSession(5)));
    assert_eq!(user.children(parent).collect::<Vec<_>>(), [child, front]);
    SESSION.with_borrow_mut(|state| state.reject_raise = false);
    assert_eq!(user.bring_window_to_top(child), Ok(()));
    assert_eq!(user.children(parent).collect::<Vec<_>>(), [front, child]);
    SESSION.with_borrow(|state| assert_eq!(state.raises, [identity]));

    let inherited = Name(b"inherited atom");
    user.set_prop(parent, inherited, 1).unwrap();
    SESSION.with_borrow_mut(|state| {
        assert_eq!(state.property_atoms, [(replacement, b"inherited atom".to_vec())]);
        state.property_atoms.clear();
        state.process = 30;
    });
    user.set_prop(parent, inherited, 2).unwrap();
    assert_eq!(user.get_prop(parent, inherited), Ok(Some(2)));
    SESSION.with_borrow(|state| {
        assert_eq!(state.property_atoms.len(), 1);
        assert_eq!(state.property_atoms[0].0.process, 30);
        assert_eq!(state.property_atoms[0].1, b"inherited atom");
    });

    use dcpu32_win_user::{ShowWindowMode, TileColumn};
    let hidden = user.create_window(WindowSpec {
        class, parent: None, rect, title: b"Hidden", visible: false,
    }).unwrap();
    let hidden_id = user.session_window(hidden).unwrap().id;
    SESSION.with_borrow_mut(|state| state.snapshots.clear());
    user.show_window_mode(hidden, ShowWindowMode::Fullscreen).unwrap();
    SESSION.with_borrow(|state| {
        assert_eq!(state.snapshots.len(), 1);
        let record = state.snapshots[0].iter().find(|record| record.id == hidden_id).unwrap();
        assert_eq!(record.pointer_bounds, Some(Rect::new(0, 0, 100, 100)));
        assert!(record.raise);
    });
    user.show_window_mode(hidden, ShowWindowMode::Open).unwrap();
    let tile = user.create_window(WindowSpec {
        class, parent: None, rect, title: b"Tile", visible: false,
    }).unwrap();
    let tile_id = user.session_window(tile).unwrap().id;
    SESSION.with_borrow_mut(|state| state.snapshots.clear());
    user.show_window_mode(tile, ShowWindowMode::Column(TileColumn::Rightmost)).unwrap();
    SESSION.with_borrow(|state| {
        assert_eq!(state.snapshots.len(), 1);
        let record = state.snapshots[0].iter().find(|record| record.id == tile_id).unwrap();
        assert_eq!(record.pointer_bounds, Some(user.get_window_rect(tile).unwrap()));
        assert!(record.tile_origin.is_some());
        assert!(record.raise);
    });

    let before = user.get_window_rect(front).unwrap();
    SESSION.with_borrow_mut(|state| state.reject_parent = true);
    assert_eq!(user.set_window_parent(front, None), Err(Error::WindowSession(5)));
    assert_eq!(user.get_parent(front), Ok(Some(parent)));
    assert_eq!(user.get_window_rect(front), Ok(before));
    SESSION.with_borrow_mut(|state| state.reject_parent = false);
    assert_eq!(user.set_window_parent(front, None), Ok(Some(parent)));
    assert_eq!(user.get_parent(front), Ok(None));
    assert_eq!(user.get_window_rect(front), Ok(before));
}

#[test]
fn child_enumeration_visits_depth_first_and_skips_removed_descendants() {
    let mut user = User::new(40, 40);
    let class = user
        .register_class(
            b"Tree",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let rect = Rect::new(0, 0, 20, 20);
    let parent = add_window(&mut user, class, None, rect, b"Parent");
    let back = add_window(&mut user, class, Some(parent), rect, b"Back");
    let front = add_window(&mut user, class, Some(parent), rect, b"Front");
    let grandchild = add_window(&mut user, class, Some(front), rect, b"Grandchild");
    let owned = user
        .create_popup_window(
            WindowSpec {
                class,
                parent: None,
                rect,
                title: b"Owned",
                visible: true,
            },
            Some(parent),
        )
        .unwrap();
    let mut visited = Vec::new();
    assert_eq!(
        user.enum_child_windows(parent, 7, |_, handle, arg| {
            assert_eq!(arg, 7);
            visited.push(handle);
            handle != grandchild
        }),
        Ok(false)
    );
    assert_eq!(visited, [front, grandchild]);
    visited.clear();
    let mut created = None;
    assert_eq!(user.enum_child_windows(parent, 0, |user, handle, _| {
        visited.push(handle);
        if handle == front {
            created = Some(add_window(user, class, Some(front), rect, b"Created"));
        }
        true
    }), Ok(true));
    assert_eq!(visited, [front, created.unwrap(), grandchild, back]);
    visited.clear();
    assert_eq!(
        user.enum_child_windows(parent, 0, |user, handle, _| {
            visited.push(handle);
            if handle == front {
                user.destroy_window(front).unwrap();
            }
            true
        }),
        Ok(true)
    );
    assert_eq!(visited, [front, back]);
    let middle = add_window(&mut user, class, Some(parent), rect, b"Middle");
    let first = add_window(&mut user, class, Some(parent), rect, b"First");
    visited.clear();
    assert_eq!(user.enum_child_windows(parent, 0, |user, handle, _| {
        visited.push(handle);
        if handle == first {
            user.bring_window_to_top(back).unwrap();
        }
        true
    }), Ok(true));
    assert_eq!(visited, [first, middle]);
    assert!(user.is_window(owned));
}

#[test]
fn child_hit_test_uses_parent_client_coordinates_and_returns_direct_child() {
    let mut user = User::new(100, 100);
    let class = user
        .register_class(
            b"Tree",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let parent = add_window(&mut user, class, None, Rect::new(20, 10, 65, 73), b"Parent");
    let menu = user.create_menu().unwrap();
    user.set_menu(parent, Some(menu)).unwrap();
    let rect = Rect::new(2, 3, 22, 23);
    let back = add_window(&mut user, class, Some(parent), rect, b"Back");
    let front = add_window(&mut user, class, Some(parent), rect, b"Front");
    let grandchild = add_window(
        &mut user,
        class,
        Some(front),
        Rect::new(0, 0, 5, 5),
        b"Grandchild",
    );
    let inside = Point::new(3, 4);
    let screen = user.client_to_screen(parent, inside).unwrap();
    assert_eq!(user.window_from_point(screen), Some(grandchild));
    assert_eq!(
        user.child_window_from_point(parent, inside),
        Ok(Some(front))
    );
    user.enable_window(front, false).unwrap();
    assert_eq!(user.child_window_from_point(parent, inside), Ok(Some(back)));
    user.show_window(back, false).unwrap();
    assert_eq!(
        user.child_window_from_point(parent, inside),
        Ok(Some(parent))
    );
    assert_eq!(
        user.child_window_from_point(parent, Point::new(-1, 0)),
        Ok(None)
    );
}
