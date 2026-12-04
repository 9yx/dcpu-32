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
fn oem_menu_queries_share_fallback_lookup_and_missing_results() {
    let mut user = User::new(40, 30);
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"Sub")))
        .unwrap();
    let wide_id = 0x1_002a;
    for (kind, label) in [
        (MenuItemKind::Command(wide_id), &b"Wide"[..]),
        (MenuItemKind::Command(42), &b"Small"[..]),
        (MenuItemKind::Command(u32::MAX), &b"Last"[..]),
        (MenuItemKind::Separator, &b""[..]),
    ] {
        user.change_menu(popup, MenuChange::Append(make_item(kind, label))).unwrap();
    }
    let mut output = [0xaa; 5];
    assert_eq!(user.get_menu_string(root, MenuSelector::Position(wide_id), &mut output), Ok(4));
    assert_eq!(&output, b"Wide\0");
    assert_eq!(user.get_menu_string(root, MenuSelector::Command(u32::MAX), &mut output), Ok(4));
    assert_eq!(&output, b"Last\0");
    for missing in [MenuSelector::Command(999), MenuSelector::Position(999), MenuSelector::Position(u32::MAX)] {
        assert_eq!(user.get_menu_string(root, missing, &mut output), Ok(0));
        assert_eq!(&output, b"Last\0");
        assert_eq!(user.check_menu_item(root, missing, true), Ok(false));
        assert_eq!(user.enable_menu_item(root, missing, MenuAvailability::Disabled), Ok(MenuAvailability::Enabled));
    }
    assert_eq!(user.get_menu_string(root, MenuSelector::Command(wide_id), &mut []), Ok(0));
    assert_eq!(user.check_menu_item(root, MenuSelector::Position(wide_id), true), Ok(false));
    assert!(user.menu_item(popup, MenuSelector::Position(0)).unwrap().checked);
    assert!(!user.menu_item(popup, MenuSelector::Position(1)).unwrap().checked);
    let separator = MenuSelector::Position(3);
    assert_eq!(user.check_menu_item(popup, separator, true), Ok(false));
    assert_eq!(user.check_menu_item(popup, separator, false), Ok(true));
    assert_eq!(user.enable_menu_item(popup, separator, MenuAvailability::Grayed), Ok(MenuAvailability::Disabled));
    assert_eq!(user.enable_menu_item(popup, separator, MenuAvailability::Enabled), Ok(MenuAvailability::Grayed));
    user.destroy_menu(root).unwrap();
    assert_eq!(user.get_menu_string(root, MenuSelector::Position(0), &mut output), Err(Error::InvalidMenu));
}

#[test]
fn change_menu_falls_back_to_nested_command_and_preserves_highlight_on_replace() {
    let mut user = User::new(100, 100);
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    let wide_id = 0x1_002a;
    let root_item = make_item(MenuItemKind::Command(wide_id), b"Root");
    user.change_menu(root, MenuChange::Append(root_item)).unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"Popup"))).unwrap();
    let original = make_item(MenuItemKind::Command(wide_id), b"Original");
    user.change_menu(popup, MenuChange::Append(original)).unwrap();
    let selector = MenuSelector::Position(wide_id);
    let inserted = make_item(MenuItemKind::Command(10), b"Inserted");
    user.change_menu(root, MenuChange::Insert(selector, inserted)).unwrap();
    assert_eq!(user.menu_item(popup, MenuSelector::Position(0)), Ok(inserted));
    assert_eq!(user.menu_item(popup, MenuSelector::Position(1)), Ok(original));

    assert_eq!(user.menu_item_state(root, wide_id, MF_HILITE | MF_CHECKED, MF_HILITE | MF_CHECKED), Ok(0));
    let replacement = make_item(MenuItemKind::Command(wide_id), b"Replacement");
    user.change_menu_with_break(root, MenuChange::Replace(selector, replacement), MenuBreak::Divider).unwrap();
    assert_eq!(user.menu_item(popup, MenuSelector::Position(1)), Ok(replacement));
    assert_eq!(user.menu_item_state(root, wide_id, 0, MF_HILITE | MF_CHECKED | MF_MENUBARBREAK), Ok(MF_HILITE | MF_MENUBARBREAK));
    user.change_menu(root, MenuChange::Delete(selector)).unwrap();
    assert_eq!(user.menu_item(root, MenuSelector::Position(0)), Ok(root_item));
    assert_eq!(user.menu_item(popup, MenuSelector::Position(1)), Err(Error::InvalidParameter));

    let missing = MenuSelector::Position(99);
    for edit in [MenuChange::Insert(missing, inserted), MenuChange::Replace(missing, replacement), MenuChange::Delete(missing)] {
        assert_eq!(user.change_menu(root, edit), Err(Error::InvalidParameter));
    }
    assert_eq!(user.menu_item(root, MenuSelector::Position(2)), Err(Error::InvalidParameter));
    user.change_menu(root, MenuChange::Insert(MenuSelector::Position(u32::MAX), inserted)).unwrap();
    assert_eq!(user.menu_item(root, MenuSelector::Position(2)), Ok(inserted));
    assert_eq!(user.menu_item_state(root, 2, MF_BYPOSITION | MF_HILITE, MF_HILITE), Ok(0));
    let separator = make_item(MenuItemKind::Separator, b"");
    user.change_menu_with_break(root, MenuChange::Replace(MenuSelector::Position(2), separator), MenuBreak::Divider).unwrap();
    assert_eq!(user.menu_item_state(root, 2, MF_BYPOSITION, MF_DISABLED | MF_HILITE | MF_MENUBARBREAK), Ok(MF_DISABLED));
}

#[test]
fn menu_item_state_masks_both_unavailable_bits_and_searches_from_the_end() {
    let mut user = User::new(40, 30);
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    for (menu, label) in [(root, &b"earlier"[..]), (popup, &b"later"[..])] {
        user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(42), label)))
            .unwrap();
    }
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"nested")))
        .unwrap();
    let unavailable = MF_GRAYED | MF_DISABLED;
    let state = unavailable | MF_CHECKED;
    assert_eq!(user.menu_item_state(root, 42, state, state), Ok(0));
    assert_eq!(user.menu_item(root, MenuSelector::Position(0)).unwrap().label, b"earlier");
    assert!(!user.menu_item(root, MenuSelector::Position(0)).unwrap().checked);
    assert!(user.menu_item(popup, MenuSelector::Position(0)).unwrap().checked);
    assert_eq!(
        user.menu_item(popup, MenuSelector::Position(0)).unwrap().availability,
        MenuAvailability::GrayedAndDisabled,
    );

    // Out-of-range positions fall back to command lookup for the OEM entry.
    assert_eq!(user.menu_item_state(root, 42, MF_BYPOSITION, MF_GRAYED), Ok(MF_GRAYED));
    assert_eq!(
        user.enable_menu_item(root, MenuSelector::Command(42), MenuAvailability::Enabled),
        Ok(MenuAvailability::Disabled),
    );
    assert_eq!(user.check_menu_item(root, MenuSelector::Command(42), false), Ok(true));
    assert_eq!(user.menu_item_state(root, 0, MF_BYPOSITION | unavailable, unavailable), Ok(0));
    assert_eq!(user.menu_item_state(root, 0, MF_BYPOSITION, unavailable), Ok(unavailable));
    assert_eq!(user.menu_item_state(root, 999, 0, state), Ok(0));
    assert_eq!(user.menu_item_state(root, u32::MAX, MF_BYPOSITION, state), Ok(0));
    assert_eq!(user.menu_item_state(popup, 42, 0x10, 0x10), Err(Error::Unsupported));
}

#[test]
fn menu_item_state_preserves_combined_availability_from_ne_resources() {
    let mut module = *MODULE;
    let grayed_command = b"\x01\x03\x00Unavailable\0";
    let flags = module.windows(grayed_command.len())
        .position(|bytes| bytes == grayed_command)
        .unwrap();
    module[flags] |= MF_DISABLED as u8;
    let resources = Resources::parse(&module).unwrap();
    let mut user = User::new(40, 30);
    let menu = user.load_menu(&resources, MENU_ID).unwrap().unwrap();
    let unavailable = MF_GRAYED | MF_DISABLED;
    let command = MenuSelector::Command(3);
    assert_eq!(user.menu_item(menu, command).unwrap().availability, MenuAvailability::GrayedAndDisabled);
    assert_eq!(
        user.enable_menu_item(menu, command, MenuAvailability::Enabled),
        Ok(MenuAvailability::GrayedAndDisabled),
    );
    assert_eq!(
        user.enable_menu_item(menu, command, MenuAvailability::GrayedAndDisabled),
        Ok(MenuAvailability::Enabled),
    );
    assert_eq!(user.menu_item_state(menu, 3, 0, unavailable), Ok(unavailable));
}

#[test]
fn menu_resource_preserves_both_break_flags_and_menu_item_state_can_clear_them() {
    let mut module = *MODULE;
    let command = b"\x01\x03\x00Unavailable\0";
    let flags = module.windows(command.len()).position(|bytes| bytes == command).unwrap();
    let breaks = MF_MENUBREAK | MF_MENUBARBREAK;
    module[flags] |= breaks as u8;
    let mut user = User::new(120, 100);
    let resources = Resources::parse(&module).unwrap();
    let menu = user.load_menu(&resources, MENU_ID).unwrap().unwrap();
    assert_eq!(user.menu_item_state(menu, 3, 0, breaks), Ok(breaks));
    assert_eq!(user.menu_item_state(menu, 3, MF_MENUBREAK, breaks), Ok(0));
    assert_eq!(user.menu_item_state(menu, 3, 0, breaks), Ok(MF_MENUBREAK));
    assert_eq!(user.menu_item(menu, MenuSelector::Command(3)).unwrap().availability, MenuAvailability::Grayed);
}

#[test]
fn menu_resource_uses_oem_text_flags_and_disables_empty_separator() {
    let mut module = *MODULE;
    let items = module.windows(9).position(|bytes| bytes == b"ble\0\0\0\0\0\x80")
        .unwrap() + 4;
    // LoadMenu masks out the bitmap flag and still reads a NUL-terminated label.
    module[items + 4] |= 0x04;
    module[items] = (MF_GRAYED | MF_CHECKED | MF_MENUBREAK) as u8;
    let resources = Resources::parse(&module).unwrap();
    let mut user = User::new(40, 30);
    let root = user.load_menu(&resources, MENU_ID).unwrap().unwrap();
    let popup = user.get_sub_menu(root, 0).unwrap().unwrap();
    assert_eq!(
        user.menu_item(popup, MenuSelector::Position(3)),
        Ok(make_item(MenuItemKind::Command(2), b"Exit")),
    );
    assert_eq!(
        user.menu_item_state(popup, 2, MF_BYPOSITION, MF_GRAYED | MF_DISABLED | MF_CHECKED | MF_MENUBREAK),
        Ok(MF_GRAYED | MF_DISABLED),
    );
}

#[test]
fn empty_resource_items_keep_command_ids_without_exposing_submenus() {
    let mut module = *MODULE;
    // Empty command 42, empty popup with child 17, then visible command 2.
    let items = b"\x69\x2a\0\0\x18\0\x80\x11\0Hidden\0\x80\x02\0Exit\0";
    module[0x142..0x142 + items.len()].copy_from_slice(items);
    let resources = Resources::parse(&module).unwrap();
    let mut user = User::new(80, 60);
    for _ in 0..22 {
        user.create_menu().unwrap();
    }

    for _ in 0..3 {
        let menu = user.load_menu(&resources, MENU_ID).unwrap().unwrap();
        let mask = MF_GRAYED | MF_DISABLED | MF_CHECKED | MF_MENUBREAK | MF_MENUBARBREAK;
        assert_eq!(
            user.menu_item_state(menu, 42, 0, mask),
            Ok(MF_GRAYED | MF_DISABLED),
        );
        assert_eq!(user.menu_item_state(menu, 1, MF_BYPOSITION, mask), Ok(MF_DISABLED));
        assert_eq!(user.get_sub_menu(menu, 1), Ok(None));
        assert_eq!(user.menu_item_state(menu, 17, 0, mask), Ok(0));
        assert_eq!(
            user.menu_item(menu, MenuSelector::Position(2)),
            Ok(make_item(MenuItemKind::Command(2), b"Exit")),
        );
        user.destroy_menu(menu).unwrap();
    }

    let popup = user.load_menu(&resources, MENU_ID).unwrap().unwrap();
    let root = user.create_menu().unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"File")))
        .unwrap();
    let window = make_window(&mut user, |user, message| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    });
    user.set_menu(window, Some(root)).unwrap();
    user.set_focus(Some(window)).unwrap();
    click_in_bar(&mut user, Point::new(5, 5));
    key(&mut user, 0x28);
    key(&mut user, 0x0d);
    assert_eq!(user.window_data(window), Ok(2));
}

#[test]
fn explicit_creation_menu_takes_precedence_and_transfers_at_attachment() {
    let resources = Resources::parse(MODULE).unwrap();
    let mut user = User::new(120, 100);
    let class = user.register_class(b"Explicit menu", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        if matches!(message.id, WM_NCCREATE | WM_CREATE) {
            let creation = user.window_creation(window).unwrap();
            assert_eq!(creation.menu, user.get_menu(window).unwrap());
            if creation.spec.title == b"reject" && message.id == WM_NCCREATE {
                return 0;
            }
        }
        user.def_window_proc(message)
    }}).unwrap();
    user.set_class_menu_resource(class, Some((&resources, MENU_ID))).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(2, 2, 94, 72), title: b"accept", visible: false,
    };
    let menu = user.create_menu().unwrap();
    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(42), b"Explicit"))).unwrap();
    assert_eq!(user.create_window_with_menu(WindowSpec { rect: Rect::default(), ..spec }, 0, menu), Err(Error::InvalidParameter));
    let window = user.create_window_with_menu(spec, WS_CAPTION, menu).unwrap();
    assert_eq!(user.get_menu(window), Ok(Some(menu)));
    assert_eq!(user.menu_item(menu, MenuSelector::Position(0)).unwrap().label, b"Explicit");
    assert_eq!(user.create_window_with_menu(spec, 0, menu), Err(Error::InvalidParameter));

    let popup_menu = user.create_menu().unwrap();
    assert_eq!(user.create_window_with_menu(WindowSpec { parent: Some(window), ..spec }, 0, popup_menu), Err(Error::InvalidParameter));
    let popup = user.create_popup_window_with_menu(spec, Some(window), popup_menu).unwrap();
    assert_eq!(user.get_menu(popup), Ok(Some(popup_menu)));
    assert_eq!(user.get_window_owner(popup), Ok(Some(window)));
    user.destroy_window(window).unwrap();
    assert_eq!(user.destroy_menu(menu), Err(Error::InvalidMenu));
    assert_eq!(user.destroy_menu(popup_menu), Err(Error::InvalidMenu));

    let rejected = user.create_menu().unwrap();
    assert_eq!(user.create_window_with_menu(WindowSpec { title: b"reject", ..spec }, 0, rejected), Err(Error::InvalidParameter));
    assert_eq!(user.destroy_menu(rejected), Err(Error::InvalidMenu));
}

#[test]
fn replacing_a_class_menu_selector_only_changes_future_windows() {
    fn load(user: &mut User, _: u32, id: ResourceId<'_>) -> Result<Option<MenuHandle>, Error> {
        assert!(matches!(id, ResourceId::Number(0x1234_5678) | ResourceId::Name(b"File")));
        user.create_menu().map(Some)
    }
    let mut user = User::new(120, 80);
    let class = user.register_class_with_module_menu(
        ClassSelector::Name(b"Mutable menu"), Class { procedure: User::def_window_proc },
        ClassRegistration::default(), ResourceId::Number(0), load,
    ).unwrap();
    let spec = WindowSpec { class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"", visible: false };
    let first = user.create_window(spec).unwrap();
    assert_eq!(user.get_menu(first), Ok(None));
    assert_eq!(user.set_class_long(first, GCL_MENUNAME, 0x1234_5678), Ok(0));
    assert_eq!(user.get_class_word(first, GCL_MENUNAME), Ok(0x1234_5678));
    let second = user.create_window(spec).unwrap();
    let second_menu = user.get_menu(second).unwrap().unwrap();
    assert_eq!(user.set_class_word(second, GCL_MENUNAME, 0), Ok(0x1234_5678));
    let third = user.create_window(spec).unwrap();
    assert_eq!(user.get_menu(third), Ok(None));
    user.set_class_menu_selector(class, ResourceId::Name(b"File")).unwrap();
    assert_eq!(user.set_class_long(first, GCL_MENUNAME, 1), Err(Error::Unsupported));
    let fourth = user.create_window(spec).unwrap();
    assert_eq!(user.get_class_menu_name(fourth), Ok(Some(ResourceId::Name(b"File"))));
    assert_ne!(user.get_menu(fourth).unwrap().unwrap(), second_menu);
    assert_eq!(user.get_menu(second), Ok(Some(second_menu)));
    let mut previous = [0xff; 5];
    assert_eq!(
        user.replace_class_menu_name(first, ResourceId::Number(0x1234_5678), &mut previous[..3]),
        Err(Error::Capacity)
    );
    assert_eq!(
        user.replace_class_menu_name(first, ResourceId::Name(b"F\0"), &mut previous),
        Err(Error::InvalidParameter)
    );
    assert_eq!(previous, [0xff; 5]);
    assert_eq!(user.get_class_menu_name(fourth), Ok(Some(ResourceId::Name(b"File"))));
    assert_eq!(
        user.replace_class_menu_name(first, ResourceId::Number(0x1234_5678), &mut previous),
        Ok(Some(ResourceId::Name(b"File")))
    );
    assert_eq!(previous, *b"File\xff");
    assert_eq!(
        user.replace_class_menu_name(first, ResourceId::Number(0), &mut []),
        Ok(Some(ResourceId::Number(0x1234_5678)))
    );
    assert_eq!(user.replace_class_menu_name(first, ResourceId::Number(0), &mut []), Ok(None));
    assert_eq!(user.get_class_menu_name(fourth), Ok(None));
    assert_eq!(user.get_menu(second), Ok(Some(second_menu)));
}

#[test]
fn deferred_class_menu_uses_current_instance_and_owns_the_selector() {
    fn load(user: &mut User, instance: u32, id: ResourceId<'_>) -> Result<Option<MenuHandle>, Error> {
        assert_eq!(id, ResourceId::Name(b"File"));
        match instance {
            0x1234_5678 => Ok(None),
            0x8765_4321 => user.create_menu().map(Some),
            7 => user.get_menu(user.find_window(None, Some(b"Menu owner")).unwrap()),
            _ => panic!("unexpected class instance"),
        }
    }

    let mut user = User::new(120, 80);
    let mut name = *b"File";
    let class = user.register_class_with_module_menu(
        ClassSelector::Name(b"Deferred"),
        Class { procedure: User::def_window_proc },
        ClassRegistration { instance: 0x1234_5678, ..Default::default() },
        ResourceId::Name(&name),
        load,
    ).unwrap();
    name.fill(0);
    let spec = WindowSpec { class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"", visible: false };
    let first = user.create_window(spec).unwrap();
    assert_eq!(user.get_menu(first), Ok(None));
    assert_eq!(user.set_class_word(first, GCW_HINSTANCE, 0x8765_4321), Ok(0x1234_5678));
    let second = user.create_window(WindowSpec { title: b"Menu owner", ..spec }).unwrap();
    let loaded = user.get_menu(second).unwrap().unwrap();
    assert_eq!(user.get_menu(first), Ok(None));
    user.set_class_word(first, GCW_HINSTANCE, 7).unwrap();
    assert_eq!(user.create_window(spec), Err(Error::InvalidParameter));
    assert_eq!(user.get_menu(second), Ok(Some(loaded)));
    user.destroy_window(second).unwrap();
    assert_eq!(user.destroy_menu(loaded), Err(Error::InvalidMenu));
    user.set_class_word(first, GCW_HINSTANCE, 0).unwrap();
    let child = user.create_window(WindowSpec { parent: Some(first), ..spec }).unwrap();
    assert_eq!(user.get_menu(child), Ok(None));
    let explicit = user.create_menu().unwrap();
    let top = user.create_window_with_menu(spec, 0, explicit).unwrap();
    assert_eq!(user.get_menu(top), Ok(Some(explicit)));
    user.terminate_task_windows().unwrap();
}

#[test]
fn rejected_class_publication_releases_its_menu_prototype() {
    let resources = Resources::parse(MODULE).unwrap();
    let mut user = User::new(120, 80).with_window_session(WindowSession {
        process: || Ok(1),
        update_property_atom: |_, _, _| Ok(()),
        publish_classes: |names| {
            assert_eq!(names, &[b"Rejected".as_slice()]);
            Err(Error::WindowSession(5))
        },
        acquire: |_| unreachable!(),
        publish_popup_owner: |_, _| Ok(()),
        publish_window_relation: |_, _, _| Ok(()),
        read_parent_client: |_, _| Err(Error::Unsupported),
        notify_popup_owner_visibility: |_, _| Ok(()),
        publish_structural_parent: |_, _| unreachable!(),
        raise_child: |_| unreachable!(),
        publish_client_bounds: |_| unreachable!(),
        publish_child_pointer_bounds: |_| unreachable!(),
        publish_top_level: |_| unreachable!(),
        update_focus: |_, _| unreachable!(),
        capture_owner: || Ok(None),
        update_capture: |_, _| unreachable!(),
        update_system_modal: |_, _| unreachable!(),
        caret_position: || unreachable!(),
        update_caret: |_, _| unreachable!(),
        send_size_box_command: |_, _, _, _, _| Err(Error::Unsupported),
        send_broadcast: |_, _, _, _| unreachable!(),
        prepare_release: |_, _, _| unreachable!(),
        release: |_, _| unreachable!(),
    });
    for _ in 0..32 {
        assert_eq!(user.register_class_fields(
            ClassSelector::Name(b"Rejected"),
            Class { procedure: User::def_window_proc },
            ClassRegistration { menu: Some((&resources, MENU_ID)), ..Default::default() },
        ), Err(Error::WindowSession(5)));
        assert_eq!(user.find_class(b"Rejected"), None);
    }
}

#[test]
fn top_level_windows_inherit_independent_class_menus_before_creation_callbacks() {
    let resources = Resources::parse(MODULE).unwrap();
    let mut user = User::new(120, 80);
    let selector = dcpu32_win_user::ClassSelector::Name(b"Class menu");
    let procedure = Class { procedure: |user, message| {
        if message.id == WM_NCCREATE {
            let window = message.window.unwrap();
            let spec = user.window_creation(window).unwrap().spec;
            assert_eq!(user.get_menu(window).unwrap().is_some(), spec.parent.is_none() && spec.title != b"plain");
            if spec.title == b"reject" {
                return 0;
            }
        }
        user.def_window_proc(message)
    }};
    let register = |user: &mut User, id| user.register_class_fields(
        selector, procedure,
        dcpu32_win_user::ClassRegistration { menu: Some((&resources, id)), ..Default::default() },
    );
    assert_eq!(register(&mut user, ResourceId::Number(99)), Err(Error::InvalidResource));
    assert_eq!(user.find_class(b"Class menu"), None);
    let class = register(&mut user, MENU_ID).unwrap();
    assert_eq!(user.set_class_menu_resource(class, Some((&resources, ResourceId::Number(99)))), Err(Error::InvalidResource));
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"accept", visible: false,
    };
    for _ in 0..24 {
        assert_eq!(user.create_window(WindowSpec { title: b"reject", ..spec }), Err(Error::InvalidParameter));
    }
    let first = user.create_window(spec).unwrap();
    let second = user.create_window(spec).unwrap();
    let child = user.create_window(WindowSpec { parent: Some(first), ..spec }).unwrap();
    assert_eq!(GCL_MENUNAME, -8);
    assert_eq!(user.get_class_long(first, GCL_MENUNAME), Ok(1));
    assert_eq!(user.get_class_menu_name(child), Ok(Some(MENU_ID)));
    let a = user.get_menu(first).unwrap().unwrap();
    let b = user.get_menu(second).unwrap().unwrap();
    assert_ne!(a, b);
    assert_ne!(user.get_sub_menu(a, 0).unwrap(), user.get_sub_menu(b, 0).unwrap());
    assert_eq!(user.get_menu(child), Ok(None));
    let command = MenuSelector::Command(1);
    assert_eq!(user.check_menu_item(a, command, true), Ok(false));
    assert!(!user.menu_item(b, command).unwrap().checked);
    user.destroy_window(first).unwrap();
    assert_eq!(user.menu_item(a, command), Err(Error::InvalidMenu));
    assert_eq!(user.menu_item(b, command).unwrap().label, b"Close");
    let mut temporary = Vec::new();
    while let Ok(menu) = user.create_menu() {
        temporary.push(menu);
    }
    user.destroy_menu(temporary.pop().unwrap()).unwrap();
    assert_eq!(user.create_window(spec), Err(Error::Capacity));
    let reclaimed = user.create_menu().unwrap();
    user.destroy_menu(reclaimed).unwrap();
    for menu in temporary {
        user.destroy_menu(menu).unwrap();
    }
    assert_eq!(user.set_class_long(second, GCL_MENUNAME, 0), Ok(1));
    assert_eq!(user.get_class_long(second, GCL_MENUNAME), Ok(0));
    assert_eq!(user.get_menu(second), Ok(Some(b)));
    assert_eq!(user.set_class_long(second, GCL_MENUNAME, 99), Ok(0));
    assert_eq!(user.get_class_menu_name(second), Ok(Some(ResourceId::Number(99))));
    let plain = user.create_window(WindowSpec { title: b"plain", ..spec }).unwrap();
    assert_eq!(user.get_menu(plain), Ok(None));
}

#[test]
fn class_menu_keeps_an_owned_named_selector_and_preserves_it_on_failed_replacement() {
    let mut user = User::new(120, 80);
    let class = user.register_class(b"Named menu", Class { procedure: User::def_window_proc }).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 80, 60), title: b"", visible: false,
    };
    let first = user.create_window(spec).unwrap();
    {
        let mut named = *MODULE;
        // Change RT_MENU's numeric ID to the existing length-prefixed name X.
        named[0xd8..0xda].copy_from_slice(&0x0065_u16.to_le_bytes());
        let resources = Resources::parse(&named).unwrap();
        user.set_class_menu_resource(class, Some((&resources, ResourceId::Name(b"X")))).unwrap();
    }
    let resources = Resources::parse(MODULE).unwrap();
    assert_eq!(user.set_class_menu_resource(class, Some((&resources, ResourceId::Number(99)))), Err(Error::InvalidResource));
    assert_eq!(user.get_class_menu_name(first), Ok(Some(ResourceId::Name(b"X"))));
    assert_eq!(user.get_class_long(first, GCL_MENUNAME), Err(Error::Unsupported));
    assert_eq!(user.get_class_word(first, GCL_MENUNAME), Err(Error::Unsupported));
    assert_eq!(user.get_menu(first), Ok(None));
    let second = user.create_window(spec).unwrap();
    assert!(user.get_menu(second).unwrap().is_some());
    user.set_class_menu_resource(class, Some((&resources, MENU_ID))).unwrap();
    assert_eq!(user.get_class_menu_name(first), Ok(Some(MENU_ID)));
    assert_eq!(user.get_class_long(second, GCL_MENUNAME), Ok(1));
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
    let window = make_window(&mut user, User::def_window_proc);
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
fn display_accelerator_presents_inversion_before_command_and_restores_it_afterward() {
    let mut user = User::new(100, 80);
    let resources = Resources::parse(MODULE).unwrap();
    let menu = user.load_menu(&resources, MENU_ID).unwrap().unwrap();
    let window = make_window(&mut user, User::def_window_proc);
    user.set_menu(window, Some(menu)).unwrap();
    user.set_window_procedure_on_display(window, Some(|user, message, gdi, dc| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc_on_display(message, gdi, dc)
    })).unwrap();
    let mut pixels = [0; 100 * 80];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(100, 80, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.draw_menu_bar(window, &mut gdi, dc).unwrap();
    let sample = Point::new(2, 2);
    let normal = gdi.get_pixel(dc, sample).unwrap();
    let input = Message::window(window, WM_CHAR, u32::from(b'c'), 0);

    for (flags, expected_frames) in [(0, 2), (0x02, 0)] {
        let mut module = *MODULE;
        module[0x12c] = flags;
        let resources = Resources::parse(&module).unwrap();
        let table = load_accelerators(&resources, MENU_ID).unwrap().unwrap();
        user.set_window_data(window, 0).unwrap();
        let mut frames = 0;
        assert_eq!(
            user.translate_accelerator_on_display(
                window, table, &input, KeyModifiers::default(), (&mut gdi, dc),
                |user, gdi| {
                    assert_eq!(user.window_data(window), Ok(frames));
                    assert_eq!(gdi.get_pixel(dc, sample).unwrap() == normal, frames == 1);
                    frames += 1;
                    Ok(())
                },
            ),
            Ok(true),
        );
        assert_eq!(frames, expected_frames);
        assert_eq!(user.window_data(window), Ok(1));
        assert_eq!(gdi.get_pixel(dc, sample), Ok(normal));
    }
}

#[test]
fn accelerator_highlight_is_visible_during_command_and_cleared_on_detach() {
    let mut user = User::new(100, 80);
    let resources = Resources::parse(MODULE).unwrap();
    let menu = user.load_menu(&resources, MENU_ID).unwrap().unwrap();
    let window = make_window(&mut user, |user, message| {
        let window = message.window.unwrap();
        if message.id == WM_COMMAND {
            let menu = user.get_menu(window).unwrap().unwrap();
            let previous = user.menu_item_state(menu, 0, MF_BYPOSITION, MF_HILITE).unwrap();
            user.menu_item_state(menu, 0, MF_BYPOSITION | previous, MF_HILITE).unwrap();
            user.set_window_data(window, previous).unwrap();
            user.change_menu(menu, MenuChange::Delete(MenuSelector::Command(message.wparam))).unwrap();
            assert_eq!(user.set_menu(window, None), Ok(Some(menu)));
            return 0;
        }
        user.def_window_proc(message)
    });
    let input = Message::window(window, WM_CHAR, u32::from(b'c'), 0);
    let popup = user.get_sub_menu(menu, 0).unwrap().unwrap();
    for (flags, expected) in [(0, MF_HILITE), (0x02, 0)] {
        let mut module = *MODULE;
        module[0x12c] = flags;
        let resources = Resources::parse(&module).unwrap();
        let accelerators = load_accelerators(&resources, MENU_ID).unwrap().unwrap();
        user.set_menu(window, Some(menu)).unwrap();
        assert_eq!(user.translate_accelerator(window, accelerators, &input, KeyModifiers::default()), Ok(true));
        assert_eq!(user.window_data(window), Ok(expected));
        assert_eq!(user.menu_item_state(menu, 0, MF_BYPOSITION, MF_HILITE), Ok(0));
        user.change_menu(popup, MenuChange::Append(make_item(MenuItemKind::Command(1), b"Close"))).unwrap();
    }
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
            _ => return user.def_window_proc(msg),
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
fn menu_bar_wraps_using_row_height_for_paint_hit_testing_and_child_origin() {
    let mut user = User::new(120, 100);
    let class = user.register_class(b"wrap", Class { procedure: |user, message| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            0
        } else {
            user.def_window_proc(message)
        }
    }}).unwrap();
    let owner = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(10, 10, 92, 90), title: b"Owner", visible: true,
    }).unwrap();
    let child = user.create_window(WindowSpec {
        class, parent: Some(owner), rect: Rect::new(2, 0, 8, 6), title: b"Child", visible: true,
    }).unwrap();
    let mut gdi = Gdi::new();
    let mut pixels = [0; 120 * 100];
    let mut image = [0xff; 48];
    let display = gdi.create_bitmap(120, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, display).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let bitmap = gdi.create_packed_bitmap(6, 24, 1, 1, &mut image).unwrap();
    let bitmap = MenuBitmap::new(&gdi, bitmap).unwrap();
    let menu = user.create_menu().unwrap();
    for item in [
        make_item(MenuItemKind::Command(1), b"AB"),
        make_item(MenuItemKind::BitmapCommand(2, bitmap), b""),
        make_item(MenuItemKind::Command(3), b"XYZ"),
    ] {
        user.change_menu(menu, MenuChange::Append(item)).unwrap();
    }
    user.set_menu(owner, Some(menu)).unwrap();
    assert_eq!(user.menu_bar_bounds(owner), Ok(Rect::new(10, 10, 92, 35)));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(12, 35, 18, 41)));
    user.move_window(owner, Rect::new(10, 10, 58, 90)).unwrap();
    assert_eq!(user.menu_bar_bounds(owner), Ok(Rect::new(10, 10, 58, 53)));
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(12, 53, 18, 59)));
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 48, 37)));
    let second_row = Point::new(11, 36);
    assert_eq!(user.menu_bar_item_at(owner, second_row), Ok(Some(2)));
    assert_eq!(user.menu_bar_item_at(owner, Point::new(37, 34)), Ok(Some(1)));
    user.hilite_menu_item(owner, menu, MenuSelector::Position(2), true).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, second_row), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(11, 34)), Ok(ColorRef::WHITE));
    click_in_bar(&mut user, second_row);
    assert_eq!(user.window_data(owner), Ok(3));

    user.change_menu(menu, MenuChange::Delete(MenuSelector::Position(2))).unwrap();
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(12, 53, 18, 59)));
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(12, 35, 18, 41)));
}

#[test]
fn change_menu_preserves_live_bar_item_positions_until_draw() {
    let mut user = User::new(160, 100);
    let window = make_window(&mut user, |user, message| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    });
    user.move_window(window, Rect::new(10, 10, 150, 90)).unwrap();
    let menu = user.create_menu().unwrap();
    let item = |command, label| make_item(MenuItemKind::Command(command), label);
    for (command, label) in [(1, &b"A"[..]), (2, &b"B"[..]), (3, &b"C"[..])] {
        user.change_menu(menu, MenuChange::Append(item(command, label))).unwrap();
    }
    user.set_menu(window, Some(menu)).unwrap();
    let bounds = user.menu_bar_bounds(window).unwrap();
    let point = |x| Point::new(bounds.left + x, bounds.top + 1);
    assert_eq!(user.menu_bar_item_at(window, point(20)), Ok(Some(1)));
    assert_eq!(user.menu_bar_item_at(window, point(37)), Ok(Some(2)));

    user.change_menu(menu, MenuChange::Replace(MenuSelector::Position(0), item(1, b"Longer"))).unwrap();
    assert_eq!(user.menu_bar_item_at(window, point(20)), Ok(Some(1)));
    user.change_menu(menu, MenuChange::Insert(MenuSelector::Position(1), item(4, b"X"))).unwrap();
    assert_eq!(user.menu_bar_item_at(window, point(20)), Ok(Some(1)));
    click_in_bar(&mut user, point(20));
    assert_eq!(user.window_data(window), Ok(4));
    assert_eq!(user.menu_bar_item_at(window, point(37)), Ok(Some(3)));
    user.change_menu(menu, MenuChange::Append(item(5, b"D"))).unwrap();
    assert_eq!(user.menu_bar_item_at(window, point(55)), Ok(None));
    user.change_menu(menu, MenuChange::Delete(MenuSelector::Position(2))).unwrap();
    assert_eq!(user.menu_bar_item_at(window, point(37)), Ok(Some(2)));

    let mut gdi = Gdi::new();
    let mut pixels = [0; 160 * 100];
    let bitmap = gdi.create_bitmap(160, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.draw_menu_bar(window, &mut gdi, dc).unwrap();
    for (x, index) in [(20, 0), (37, 0), (60, 1), (80, 2), (100, 3)] {
        assert_eq!(user.menu_bar_item_at(window, point(x)), Ok(Some(index)));
    }
    click_in_bar(&mut user, point(20));
    assert_eq!(user.window_data(window), Ok(1));
}

#[test]
fn change_menu_preserves_open_dropdown_until_reopen_or_anchor_removal() {
    let mut user = User::new(200, 150);
    let owner = make_window(&mut user, |user, message| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    });
    user.move_window(owner, Rect::new(5, 5, 195, 140)).unwrap();
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    let item = |command, label| make_item(MenuItemKind::Command(command), label);
    let slot = MenuSelector::Position;
    user.change_menu(root, MenuChange::Append(item(1, b"A"))).unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"B"))).unwrap();
    user.change_menu(popup, MenuChange::Append(item(2, b"C"))).unwrap();
    user.change_menu(popup, MenuChange::Append(item(3, b"D"))).unwrap();
    user.set_menu(owner, Some(root)).unwrap();
    let bar = user.menu_bar_bounds(owner).unwrap();
    let anchor = Point::new(bar.left + 20, bar.top + 1);
    click_in_bar(&mut user, anchor);
    click(&mut user, WM_LBUTTONUP, anchor);
    let captured = user.get_capture().unwrap();
    let old = user.get_window_rect(captured).unwrap();
    let second = Point::new(old.left + 3, old.top + 19);

    user.change_menu(root, MenuChange::Delete(slot(0))).unwrap();
    user.change_menu(popup, MenuChange::Insert(slot(1), item(4, b"Inserted"))).unwrap();
    user.change_menu(popup, MenuChange::Replace(slot(1), item(5, b"Replacement"))).unwrap();
    user.change_menu(popup, MenuChange::Delete(slot(2))).unwrap();
    user.change_menu(popup, MenuChange::Append(item(6, b"Tail"))).unwrap();
    assert_eq!(user.get_capture(), Some(captured));
    assert_eq!(user.get_window_rect(captured), Ok(old));
    click(&mut user, WM_LBUTTONDOWN, second);
    click(&mut user, WM_LBUTTONUP, second);
    assert_eq!(user.window_data(owner), Ok(5));

    click_in_bar(&mut user, anchor);
    click(&mut user, WM_LBUTTONUP, anchor);
    let reopened = user.get_capture().unwrap();
    let next = user.get_window_rect(reopened).unwrap();
    assert!(next.right - next.left > old.right - old.left);
    assert!(next.bottom - next.top > old.bottom - old.top);
    let last = Point::new(next.left + 3, next.bottom - 2);
    click(&mut user, WM_LBUTTONDOWN, last);
    click(&mut user, WM_LBUTTONUP, last);
    assert_eq!(user.window_data(owner), Ok(6));

    click_in_bar(&mut user, anchor);
    click(&mut user, WM_LBUTTONUP, anchor);
    let reopened = user.get_capture().unwrap();
    user.change_menu(root, MenuChange::Delete(slot(0))).unwrap();
    assert_eq!(user.get_capture(), None);
    assert!(!user.is_window(reopened));
    assert_eq!(user.menu_item(popup, slot(0)), Err(Error::InvalidMenu));
}

#[test]
fn draw_menu_bar_preserves_only_visible_clean_client_pixels() {
    let mut user = User::new(100, 100);
    let class = user.register_class(b"Reflow copy", Class { procedure: User::def_window_proc }).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(10, 10, 90, 90), title: b"", visible: true,
    };
    let owner = user.create_window(spec).unwrap();
    user.create_popup_window(WindowSpec {
        rect: Rect::new(26, 34, 32, 41),
        ..spec
    }, None).unwrap();
    user.create_popup_window(WindowSpec {
        rect: Rect::new(45, 52, 54, 58),
        ..spec
    }, None).unwrap();
    let mut gdi = Gdi::new();
    let mut pixels = [0; 100 * 100];
    let bitmap = gdi.create_bitmap(100, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let menu = user.create_menu().unwrap();
    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(1), b""))).unwrap();
    let client_pixel = Point::new(15, 20);
    let marker = ColorRef::rgb(7, 61, 93);
    gdi.set_pixel(dc, client_pixel, marker).unwrap();
    user.validate_rect(owner, None).unwrap();
    assert_eq!(user.set_menu_on_display(owner, Some(menu), &mut gdi, dc), Ok(None));
    assert_eq!(gdi.get_pixel(dc, Point::new(40, 11)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(15, 38)), Ok(marker));
    let child = user.create_window(WindowSpec {
        parent: Some(owner), rect: Rect::new(60, 0, 68, 6), ..spec
    }).unwrap();
    assert!(!user.set_menu_oem(child, None, &mut gdi, dc));
    assert!(!user.draw_menu_bar_oem(child, &mut gdi, dc));
    assert_eq!(user.get_menu(child), Ok(None));
    user.destroy_window(child).unwrap();
    let clean = Point::new(15, 35);
    let dirty = Point::new(12, 36);
    let covered = Point::new(28, 38);
    let destination_covered = Point::new(48, 36);
    for point in [clean, dirty, covered, destination_covered] {
        gdi.set_pixel(dc, point, ColorRef::WHITE).unwrap();
    }
    user.validate_rect(owner, None).unwrap();
    user.invalidate_rect(owner, Some(Rect::new(2, 8, 3, 9)), false).unwrap();
    user.change_menu_with_break(
        menu,
        MenuChange::Append(make_item(MenuItemKind::Command(2), b"")),
        MenuBreak::Plain,
    ).unwrap();
    assert_eq!(user.client_to_screen(owner, Point::default()), Ok(Point::new(10, 28)));
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    let shift = |point: Point| Point::new(point.x, point.y + 18);
    assert_eq!(gdi.get_pixel(dc, shift(clean)), Ok(ColorRef::WHITE));
    for point in [dirty, covered] {
        assert_eq!(gdi.get_pixel(dc, shift(point)), Ok(ColorRef::BLACK));
    }
    assert_eq!(gdi.get_pixel(dc, shift(destination_covered)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, covered), Ok(ColorRef::WHITE));
    user.paint(owner, &mut gdi, dc, |_, _, paint| {
        assert!(!paint.visible_region().contains(shift(clean)));
        assert!(paint.visible_region().contains(shift(dirty)));
        assert!(paint.visible_region().contains(shift(covered)));
        Ok(())
    }).unwrap();

    user.show_window(owner, false).unwrap();
    let before = user.get_client_rect(owner).unwrap();
    user.change_menu_with_break(
        menu,
        MenuChange::Append(make_item(MenuItemKind::Command(3), b"")),
        MenuBreak::Plain,
    ).unwrap();
    assert!(user.draw_menu_bar_oem(owner, &mut gdi, dc));
    assert_eq!(user.get_client_rect(owner), Ok(before));
    user.show_window(owner, true).unwrap();
    assert!(user.draw_menu_bar_oem(owner, &mut gdi, dc));
    assert_eq!(user.get_client_rect(owner).unwrap().bottom, before.bottom - 18);
    assert!(user.set_menu_oem(owner, None, &mut gdi, dc));
    assert_eq!(user.get_menu(owner), Ok(None));
}

#[test]
fn oem_draw_menu_bar_measures_prefixes_for_layout_hit_testing_and_highlight() {
    let mut user = User::new(120, 100);
    let class = user.register_class(b"MeasuredBar", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(10, 10, 78, 90), title: b"", visible: true,
    }).unwrap();
    let mut pixels = [0; 120 * 100];
    let mut image = [0xff; 48];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 100, &mut pixels).unwrap();
    let dc = gdi.create_dc(dcpu32_gdi::DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    gdi.set_text_character_extra(dc, 6).unwrap();
    let menu = user.create_menu().unwrap();
    for (command, label) in [(1, &b"AAA\tIgnored shortcut"[..]), (2, &b"AAA"[..])] {
        user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(command), label))).unwrap();
    }
    user.set_menu(window, Some(menu)).unwrap();
    assert_eq!(user.menu_bar_bounds(window).unwrap().bottom, 28);
    user.set_menu(window, None).unwrap();
    assert!(user.set_menu_oem(window, Some(menu), &mut gdi, dc));
    let measured_width = gdi.text_extent(dc, b"AAA").unwrap().x + 16;
    let metrics = gdi.text_metrics(dc).unwrap();
    let text_height = (metrics.height + metrics.external_leading) as i32;
    assert!(measured_width < 68);
    assert_eq!(user.menu_bar_bounds(window).unwrap().bottom, 10 + 2 * text_height + 1);
    let first_last = Point::new(10 + measured_width - 1, 11);
    let first_after = Point::new(first_last.x + 1, first_last.y);
    assert_eq!(user.menu_bar_item_at(window, first_last), Ok(Some(0)));
    assert_eq!(user.menu_bar_item_at(window, first_after), Ok(None));
    assert_eq!(user.menu_bar_item_at(window, Point::new(11, 10 + text_height)), Ok(Some(1)));
    assert_eq!(user.menu_bar_item_at(window, Point::new(11, 10 + 2 * text_height)), Ok(None));
    let edge = gdi.get_pixel(dc, first_last).unwrap();
    let after = gdi.get_pixel(dc, first_after).unwrap();
    user.hilite_menu_item_on_display(window, menu, MenuSelector::Position(0), true, &mut gdi, dc).unwrap();
    assert_ne!(gdi.get_pixel(dc, first_last), Ok(edge));
    assert_eq!(gdi.get_pixel(dc, first_after), Ok(after));

    gdi.set_text_character_extra(dc, 7).unwrap();
    assert!(user.set_menu_oem(window, Some(menu), &mut gdi, dc));
    assert_eq!(user.menu_bar_item_at(window, first_after), Ok(Some(0)));

    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Separator, b""))).unwrap();
    let bitmap = gdi.create_packed_bitmap(6, 24, 1, 1, &mut image).unwrap();
    let bitmap = MenuBitmap::new(&gdi, bitmap).unwrap();
    user.change_menu_with_break(
        menu,
        MenuChange::Append(make_item(MenuItemKind::BitmapCommand(3, bitmap), b"")),
        MenuBreak::Plain,
    ).unwrap();
    assert!(text_height < 16);
    let view = user.get_dc(Some(window), &mut gdi, dc).unwrap();
    let previous_origin = gdi.dc_origin(view).unwrap();
    assert!(user.draw_menu_bar_oem(window, &mut gdi, dc));
    assert_ne!(gdi.dc_origin(view), Ok(previous_origin));
    assert_eq!(gdi.dc_origin(view), Ok(user.client_to_screen(window, Point::default()).unwrap()));
    assert!(user.release_dc(Some(window), view, &mut gdi).unwrap());
    let bitmap_top = 10 + text_height + 16;
    assert_eq!(user.menu_bar_item_at(window, Point::new(11, bitmap_top - 1)), Ok(None));
    assert_eq!(user.menu_bar_item_at(window, Point::new(11, bitmap_top)), Ok(Some(3)));
    assert_eq!(user.menu_bar_item_at(window, Point::new(11, bitmap_top + 23)), Ok(Some(3)));
    assert_eq!(user.menu_bar_item_at(window, Point::new(11, bitmap_top + 24)), Ok(None));
    assert_eq!(user.menu_bar_bounds(window).unwrap().bottom, bitmap_top + 24 + 1);

    let oversized = user.create_menu().unwrap();
    for (command, label) in [(1, &b"AAAAAAAA"[..]), (2, &b"AA"[..])] {
        user.change_menu(oversized, MenuChange::Append(make_item(MenuItemKind::Command(command), label))).unwrap();
    }
    user.set_system_menu_enabled(window, true).unwrap();
    assert!(gdi.text_extent(dc, b"AAAAAAAA").unwrap().x + 16 > 68);
    assert!(user.set_menu_oem(window, Some(oversized), &mut gdi, dc));
    let bar = user.menu_bar_bounds(window).unwrap();
    let x = bar.left + 21;
    assert_eq!(user.menu_bar_item_at(window, Point::new(x, bar.top)), Ok(Some(0)));
    assert_eq!(user.menu_bar_item_at(window, Point::new(x, bar.top + text_height)), Ok(Some(1)));
    let empty = user.create_menu().unwrap();
    user.set_system_menu_enabled(window, false).unwrap();
    assert!(user.set_menu_oem(window, Some(empty), &mut gdi, dc));
    let bar = user.menu_bar_bounds(window).unwrap();
    assert_eq!(bar.bottom - bar.top, 1);
    assert_eq!(user.menu_bar_item_at(window, Point::new(bar.left, bar.top)), Ok(None));

    user.set_window_procedure(window, |user, message| {
        if matches!(message.id, WM_NCCALCSIZE | WM_MOVE | WM_SIZE) {
            let window = message.window.unwrap();
            let seen = user.window_data(window).unwrap();
            user.set_window_data(window, seen + 1).unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    user.change_menu(empty, MenuChange::Append(make_item(MenuItemKind::Command(6), b"AA"))).unwrap();
    let invalid = gdi.create_compatible_dc().unwrap();
    gdi.delete_dc(invalid).unwrap();
    assert!(user.draw_menu_bar_oem(window, &mut gdi, invalid));
    assert_eq!(user.window_data(window), Ok(3));
    assert!(user.menu_bar_bounds(window).unwrap().bottom > bar.bottom);
    assert!(user.draw_menu_bar_oem(window, &mut gdi, dc));
    assert_eq!(user.menu_bar_bounds(window).unwrap().bottom, bar.top + text_height + 1);
    user.close_window(window).unwrap();
    assert!(user.is_iconic(window));
    user.set_window_data(window, 0).unwrap();
    assert!(user.draw_menu_bar_oem(window, &mut gdi, invalid));
    assert_eq!(user.window_data(window), Ok(0));
    user.destroy_window(window).unwrap();
    assert!(!user.draw_menu_bar_oem(window, &mut gdi, dc));
}

#[test]
fn oem_set_menu_stores_before_drawing_and_applies_hidden_changes_on_show() {
    let mut user = User::new(100, 100);
    let window = make_window(&mut user, |user, message| {
        if matches!(message.id, WM_NCCALCSIZE | WM_MOVE | WM_SIZE) {
            let window = message.window.unwrap();
            let count = user.window_data(window).unwrap();
            user.set_window_data(window, count + 1).unwrap();
        }
        user.def_window_proc(message)
    });
    let mut gdi = Gdi::new();
    let invalid = gdi.create_compatible_dc().unwrap();
    gdi.delete_dc(invalid).unwrap();
    let menu = user.create_menu().unwrap();
    let initial = user.get_client_rect(window).unwrap();
    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(1), b"A"))).unwrap();

    user.show_window(window, false).unwrap();
    user.set_window_data(window, 0).unwrap();
    assert!(user.set_menu_oem(window, Some(menu), &mut gdi, invalid));
    assert!(user.set_menu_oem(window, Some(menu), &mut gdi, invalid));
    assert_eq!(user.get_menu(window), Ok(Some(menu)));
    assert_eq!(user.get_client_rect(window), Ok(initial));
    assert_eq!(user.window_data(window), Ok(0));
    user.show_window(window, true).unwrap();
    assert!(user.get_client_rect(window).unwrap().bottom < initial.bottom);

    user.close_window(window).unwrap();
    assert!(user.is_iconic(window));
    user.set_window_data(window, 0).unwrap();
    assert!(user.set_menu_oem(window, None, &mut gdi, invalid));
    assert_eq!(user.get_menu(window), Ok(None));
    assert_eq!(user.window_data(window), Ok(0));
    assert!(user.open_icon(window).unwrap());
    assert_eq!(user.get_client_rect(window), Ok(initial));

    user.set_window_data(window, 0).unwrap();
    assert!(user.set_menu_on_display(window, Some(menu), &mut gdi, invalid).is_err());
    assert_eq!(user.get_menu(window), Ok(None));
    assert!(user.set_menu_oem(window, Some(menu), &mut gdi, invalid));
    assert_eq!(user.get_menu(window), Ok(Some(menu)));
    assert_eq!(user.window_data(window), Ok(3));
    assert!(user.get_client_rect(window).unwrap().bottom < initial.bottom);
    let stale_menu = user.create_menu().unwrap();
    user.destroy_menu(stale_menu).unwrap();
    assert!(!user.set_menu_oem(window, Some(stale_menu), &mut gdi, invalid));
    assert_eq!(user.get_menu(window), Ok(Some(menu)));
    user.destroy_window(window).unwrap();
    assert!(!user.set_menu_oem(window, None, &mut gdi, invalid));
}

#[test]
fn redraw_class_styles_invalidate_only_for_the_selected_size_axis() {
    let mut user = User::new(100, 100);
    let mut gdi = Gdi::new();
    let mut pixels = [0; 100 * 100];
    let bitmap = gdi.create_bitmap(100, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let procedure = |user: &mut User, message: Message| {
        let window = message.window.unwrap();
        if message.id == WM_NCCALCSIZE {
            let mut client = user.non_client_calc_rect(window).unwrap();
            match user.window_data(window).unwrap() {
                CS_HREDRAW => client.left += 4,
                CS_VREDRAW => client.top += 4,
                _ => {}
            }
            user.set_non_client_calc_rect(window, client).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    };
    for (name, style) in [(&b"Horizontal"[..], CS_HREDRAW), (&b"Vertical"[..], CS_VREDRAW)] {
        let class = user.register_class_with_style(name, Class { procedure }, style).unwrap();
        for axis in [CS_HREDRAW, CS_VREDRAW] {
            let window = user.create_window(WindowSpec {
                class, parent: None, rect: Rect::new(10, 10, 60, 60), title: b"", visible: true,
            }).unwrap();
            assert_eq!(user.get_class_word(window, GCW_STYLE), Ok(style));
            let sample = Point::new(5, 5);
            let old = user.client_to_screen(window, sample).unwrap();
            let target = if axis == CS_HREDRAW {
                Point::new(old.x + 4, old.y)
            } else {
                Point::new(old.x, old.y + 4)
            };
            gdi.set_pixel(dc, old, ColorRef::WHITE).unwrap();
            gdi.set_pixel(dc, target, ColorRef::BLACK).unwrap();
            user.validate_rect(window, None).unwrap();
            user.set_window_data(window, axis).unwrap();
            user.draw_menu_bar(window, &mut gdi, dc).unwrap();
            assert_eq!(user.client_to_screen(window, sample), Ok(target));
            if axis == style {
                assert_eq!(gdi.get_pixel(dc, target), Ok(ColorRef::BLACK));
                assert_eq!(user.get_update_rect(window), user.get_client_rect(window).map(Some));
            } else {
                assert_eq!(gdi.get_pixel(dc, target), Ok(ColorRef::WHITE));
                assert_eq!(user.get_update_rect(window), Ok(None));
            }
            user.destroy_window(window).unwrap();
        }
    }
}

#[test]
fn menu_layout_notifications_follow_reflow_and_do_not_reenter_themselves() {
    let mut user = User::new(80, 60);
    let owner = make_window(&mut user, |user, message| {
        let window = message.window.unwrap();
        match message.id {
            WM_MOVE => {
                assert_eq!(message.client_point, user.client_to_screen(window, Point::new(0, 0)).unwrap());
                let count = user.window_data(window).unwrap();
                user.set_window_data(window, count + 1).unwrap();
                let menu = user.get_menu(window).unwrap();
                assert_eq!(user.set_menu(window, menu), Ok(menu));
            }
            WM_SIZE => {
                let rect = user.get_client_rect(window).unwrap();
                assert_eq!(message.client_point, Point::new(rect.right, rect.bottom));
                assert_eq!(message.wparam, SIZENORMAL);
                assert_eq!(user.window_data(window).unwrap() % 3, 1);
                user.set_window_data(window, user.window_data(window).unwrap() + 2).unwrap();
            }
            _ => return user.def_window_proc(message),
        }
        0
    });
    let child_class = user.register_class(b"Menu child", Class { procedure: |user, message| {
        if message.id == WM_MOVE {
            let window = message.window.unwrap();
            assert_eq!(user.client_to_screen(window, Point::default()), Ok(message.client_point));
            user.set_window_data(window, user.window_data(window).unwrap() + 1).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let child = user.create_window(WindowSpec {
        class: child_class, parent: Some(owner), rect: Rect::new(2, 1, 10, 4), title: b"", visible: true,
    }).unwrap();
    user.set_window_data(child, 0).unwrap();
    let menu = user.create_menu().unwrap();
    for (id, label) in [(1, &b"AB"[..]), (2, &b"CD"[..])] {
        user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(id), label))).unwrap();
    }
    user.set_menu(owner, Some(menu)).unwrap();
    assert_eq!(user.window_data(owner), Ok(3));
    assert_eq!(user.window_data(child), Ok(1));
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 40, 0)));
    user.change_menu(menu, MenuChange::Delete(MenuSelector::Position(1))).unwrap();
    assert_eq!(user.window_data(owner), Ok(3));
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 40, 0)));

    let mut pixels = [0; 80 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 40, 12)));
    assert_eq!(user.window_data(owner), Ok(6));
    assert_eq!(user.window_data(child), Ok(2));
    user.paint(owner, &mut gdi, dc, |_, _, _| Ok(())).unwrap();
    assert_eq!(user.window_data(owner), Ok(6));
}

#[test]
fn a_resize_applies_pending_menu_only_when_the_inner_frame_changes() {
    let mut user = User::new(80, 90);
    let class = user.register_class(b"narrow frame", Class { procedure: User::def_window_proc }).unwrap();
    let window = user.create_window_with_frame(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 1, 80), title: b"", visible: true,
    }, WS_BORDER).unwrap();
    let menu = user.create_menu().unwrap();
    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(1), b"A"))).unwrap();
    user.set_menu(window, Some(menu)).unwrap();
    user.change_menu_with_break(menu, MenuChange::Append(make_item(MenuItemKind::Command(2), b"B")), MenuBreak::Plain).unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 0, 60)));
    user.move_window(window, Rect::new(0, 0, 2, 80)).unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 0, 60)));
    user.move_window(window, Rect::new(0, 0, 3, 80)).unwrap();
    assert_eq!(user.get_client_rect(window), Ok(Rect::new(0, 0, 1, 42)));
}

#[test]
fn attached_menu_reflow_rolls_back_if_it_overflows_child_coordinates() {
    let mut user = User::new(100, 100);
    let class = user.register_class(b"overflow", Class { procedure: User::def_window_proc }).unwrap();
    let owner = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, i32::MAX - 100, 40, i32::MAX), title: b"", visible: false,
    }).unwrap();
    let child = user.create_window(WindowSpec {
        class, parent: Some(owner), rect: Rect::new(0, 75, 4, 80), title: b"", visible: false,
    }).unwrap();
    let menu = user.create_menu().unwrap();
    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(1), b"AB"))).unwrap();
    user.set_menu(owner, Some(menu)).unwrap();
    let before = user.get_window_rect(child).unwrap();
    assert_eq!(user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(2), b"CD"))), Err(Error::InvalidParameter));
    assert_eq!(user.get_window_rect(child), Ok(before));
    assert_eq!(user.menu_item(menu, MenuSelector::Position(1)), Err(Error::InvalidParameter));
    assert_eq!(user.menu_item_state(menu, 0, MF_BYPOSITION | MF_MENUBREAK, MF_MENUBREAK), Err(Error::InvalidParameter));
    assert_eq!(user.menu_item_state(menu, 0, MF_BYPOSITION, MF_MENUBREAK), Ok(0));

    user.destroy_window(child).unwrap();
    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(2), b"CD"))).unwrap();
    let child = user.create_window(WindowSpec {
        class, parent: Some(owner), rect: Rect::new(0, 75, 4, 80), title: b"", visible: false,
    }).unwrap();
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    assert_eq!(user.draw_menu_bar(owner, &mut gdi, dc), Err(Error::InvalidParameter));
    assert_eq!(user.get_window_rect(child), Ok(before));
    user.destroy_window(child).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(user.get_client_rect(owner), Ok(Rect::new(0, 0, 40, 64)));
}

#[test]
fn explicit_breaks_wrap_the_bar_and_split_popup_paint_and_hit_testing() {
    let mut user = User::new(180, 90);
    let class = user.register_class(b"columns", Class { procedure: |user, message| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            0
        } else {
            user.def_window_proc(message)
        }
    }}).unwrap();
    let owner = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 160, 80), title: b"", visible: true,
    }).unwrap();
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Command(10), b"Start"))).unwrap();
    user.change_menu_with_break(root, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"More")), MenuBreak::Plain).unwrap();
    for (command, label, break_before) in [
        (1, &b"A"[..], MenuBreak::None),
        (2, &b"Long"[..], MenuBreak::None),
        (3, &b"B"[..], MenuBreak::Divider),
        (4, &b"C"[..], MenuBreak::Plain),
    ] {
        user.change_menu_with_break(popup, MenuChange::Append(make_item(MenuItemKind::Command(command), label)), break_before).unwrap();
    }
    user.set_menu(owner, Some(root)).unwrap();
    let break_mask = MF_MENUBREAK | MF_MENUBARBREAK;
    assert_eq!(user.menu_bar_bounds(owner).unwrap().bottom, 36);
    assert_eq!(user.menu_item_state(root, 1, MF_BYPOSITION, break_mask), Ok(MF_MENUBREAK));
    assert_eq!(user.menu_bar_bounds(owner).unwrap().bottom, 36);
    user.set_menu(owner, Some(root)).unwrap();
    assert_eq!(user.menu_bar_bounds(owner).unwrap().bottom, 18);
    assert_eq!(user.menu_item_state(root, 1, MF_BYPOSITION | MF_MENUBARBREAK, break_mask), Ok(0));
    assert_eq!(user.menu_bar_bounds(owner).unwrap().bottom, 18);
    user.set_menu(owner, Some(root)).unwrap();
    assert_eq!(user.menu_bar_bounds(owner).unwrap().bottom, 36);

    let anchor = Point::new(5, 23);
    click_in_bar(&mut user, anchor);
    click(&mut user, WM_LBUTTONUP, anchor);
    let tracked = user.get_capture().unwrap();
    let bounds = user.get_window_rect(tracked).unwrap();
    assert_eq!(bounds, Rect::new(0, 36, 128, 72));
    let mut pixels = [0; 180 * 90];
    let mut gdi = Gdi::new();
    let display = gdi.create_bitmap(180, 90, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, display).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let frame = ColorRef::rgb(32, 96, 128);
    user.set_sys_colors(&[(COLOR_WINDOWFRAME, frame)]).unwrap();
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let divider = Point::new(58, bounds.top + 2);
    let plain_gap = Point::new(93, bounds.top + 2);
    let second = Point::new(61, bounds.top + 2);
    let third = Point::new(96, bounds.top + 2);
    assert_eq!(gdi.get_pixel(dc, divider), Ok(frame));
    assert_eq!(gdi.get_pixel(dc, Point::new(divider.x, bounds.bottom - 1)), Ok(frame));
    assert_eq!(gdi.get_pixel(dc, plain_gap), Ok(ColorRef::WHITE));
    click(&mut user, WM_LBUTTONUP, divider);
    click(&mut user, WM_LBUTTONUP, Point::new(second.x, bounds.bottom - 1));
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(user.get_capture(), Some(tracked));
    click(&mut user, WM_MOUSEMOVE, second);
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, second), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, third), Ok(ColorRef::WHITE));
    click(&mut user, WM_LBUTTONUP, third);
    assert_eq!(user.window_data(owner), Ok(4));
    assert_eq!(user.get_capture(), None);

    assert_eq!(user.menu_item_state(popup, 0, MF_BYPOSITION | break_mask, break_mask), Ok(0));
    click_in_bar(&mut user, anchor);
    click(&mut user, WM_LBUTTONUP, anchor);
    let tracked = user.get_capture().unwrap();
    let bounds = user.get_window_rect(tracked).unwrap();
    assert_eq!(bounds.right, 137);
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let leading_gap = Point::new(8, bounds.top + 2);
    assert_eq!(gdi.get_pixel(dc, leading_gap), Ok(ColorRef::WHITE));
    click(&mut user, WM_LBUTTONUP, leading_gap);
    assert_eq!(user.get_capture(), Some(tracked));
    click(&mut user, WM_LBUTTONUP, Point::new(10, bounds.top + 2));
    assert_eq!(user.window_data(owner), Ok(1));
}

#[test]
fn menu_bar_uses_hercules_brushes_under_the_window_clip() {
    let mut user = User::new(720, 348);
    let class = user.register_class(b"brush-menu", Class { procedure: User::def_window_proc }).unwrap();
    let owner = user.create_window_with_frame(WindowSpec {
        class, parent: None, rect: Rect::new(13, 17, 103, 87), title: b"", visible: true,
    }, WS_CAPTION).unwrap();
    let menu = user.create_menu().unwrap();
    user.set_menu(owner, Some(menu)).unwrap();
    let bar = user.menu_bar_bounds(owner).unwrap();
    let covered = Rect::new(bar.right - 8, bar.top, bar.right, bar.bottom);
    user.create_window(WindowSpec {
        class, parent: None, rect: covered, title: b"", visible: true,
    }).unwrap();

    let mut pixels = vec![ColorRef::WHITE.raw(); 720 * 348];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(720, 348, &mut pixels).unwrap();
    let dc = gdi.create_dc(dcpu32_gdi::DeviceProfile::Hercules, bitmap).unwrap();
    let old_origin = Point::new(3, 5);
    gdi.set_brush_origin(dc, old_origin).unwrap();
    user.set_sys_colors(&[
        (COLOR_MENU, ColorRef::rgb(64, 64, 64)),
        (COLOR_WINDOWFRAME, ColorRef::rgb(192, 192, 192)),
    ]).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    for (y, rows) in [
        (bar.top, [0x88, 0x22]), (bar.top + 1, [0x88, 0x22]), (bar.bottom - 1, [0xdd, 0x77]),
    ] {
        for x in bar.left..bar.right {
            let expected = if x >= covered.left || rows[y as usize & 1] & (0x80 >> (x & 7)) != 0 {
                ColorRef::WHITE
            } else {
                ColorRef::BLACK
            };
            assert_eq!(gdi.get_pixel(dc, Point::new(x, y)), Ok(expected), "pixel ({x}, {y})");
        }
    }
    assert_eq!(gdi.set_brush_origin(dc, Point::default()), Ok(old_origin));
}

#[test]
fn bitmap_menu_uses_image_bounds_for_paint_and_command_dispatch() {
    let mut user = User::new(80, 120);
    let owner = make_window(&mut user, |user, message| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            0
        } else {
            user.def_window_proc(message)
        }
    });
    let mut pixels = [0; 80 * 120];
    let mut bits = [0; 48];
    let mut small_bits = [0xff; 4];
    for row in bits.chunks_exact_mut(2) {
        row[0] = 0x80;
    }
    let mut gdi = Gdi::new();
    let display = gdi.create_bitmap(80, 120, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, display).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let handle = gdi.create_packed_bitmap(6, 24, 1, 1, &mut bits).unwrap();
    let image = MenuBitmap::new(&gdi, handle).unwrap();
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::BitmapPopup(popup, image), b"")))
        .unwrap();
    let nested = user.create_menu().unwrap();
    for item in [make_item(MenuItemKind::BitmapCommand(42, image), b""), make_item(MenuItemKind::BitmapPopup(nested, image), b"")] {
        user.change_menu(popup, MenuChange::Append(item)).unwrap();
    }
    let small = gdi.create_packed_bitmap(6, 2, 1, 1, &mut small_bits).unwrap();
    let small_image = MenuBitmap::new(&gdi, small).unwrap();
    user.change_menu(popup, MenuChange::Append(make_item(MenuItemKind::BitmapCommand(43, small_image), b""))).unwrap();
    let mut label = [0xaa; 8];
    assert_eq!(user.get_menu_string(root, MenuSelector::Command(42), &mut label), Ok(0));
    assert_eq!(label, [0xaa; 8]);
    user.set_menu(owner, Some(root)).unwrap();
    let bar = user.menu_bar_bounds(owner).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    let sample = Point::new(bar.left + 16, bar.top);
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(sample.x + 1, sample.y)), Ok(ColorRef::BLACK));
    user.hilite_menu_item(owner, root, MenuSelector::Position(0), true).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::BLACK));

    let bar_click = Point::new(bar.left + 12, bar.top + 2);
    click_in_bar(&mut user, bar_click);
    click(&mut user, WM_LBUTTONUP, bar_click);
    let popup_window = user.get_capture().unwrap();
    assert_eq!(user.get_class_name(WindowHandle::DESKTOP), Ok(&b"#32769"[..]));
    assert_eq!(user.get_class_name(popup_window), Ok(&b"#32768"[..]));
    assert_eq!(user.get_class_word(WindowHandle::DESKTOP, GCW_STYLE), Ok(0x000b));
    assert_eq!(user.get_class_word(popup_window, GCW_STYLE), Ok(0x0080));
    assert_eq!(user.get_class_long(popup_window, GCL_MENUNAME), Ok(0));
    assert_eq!(user.get_class_word(popup_window, GCW_CBCLSEXTRA), Ok(0));
    assert_eq!(user.get_class_word(popup_window, GCW_CBWNDEXTRA), Ok(0));
    assert_eq!(user.get_window_word(popup_window, 0), Err(Error::InvalidParameter));
    assert_eq!(user.set_window_long(popup_window, 0, 7), Err(Error::InvalidParameter));
    assert_eq!(user.find_class(b"#032768"), Some(ClassHandle::MENU));
    assert_eq!(user.register_class(b"#32768", Class { procedure: User::def_window_proc }), Err(Error::NameInUse));
    assert_eq!(user.find_window_by_class(Some(ClassSelector::IntegerAtom(0x8001)), None), None);
    assert_eq!(user.find_window_by_class(Some(ClassSelector::IntegerAtom(0x8000)), None), Some(popup_window));
    let area = user.get_window_rect(popup_window).unwrap();
    assert_eq!(area.bottom - area.top, 24 + 24 + 2);
    assert_eq!(area.right - area.left, 16 + 6 + 16);
    let popup_pixel = Point::new(area.left + 16, area.top);
    assert_eq!(user.dispatch_message_on_display(Message::window(popup_window, dcpu32_win_user::WM_PAINT, 0, 0), &mut gdi, dc), Ok(0));
    assert_eq!(user.get_update_rect(popup_window), Ok(None));
    assert_eq!(gdi.get_pixel(dc, popup_pixel), Ok(ColorRef::WHITE));
    for y in 0..24 {
        for x in 0..area.right - area.left {
            let at = |dy| gdi.get_pixel(dc, Point::new(area.left + x, area.top + y + dy));
            assert_eq!(at(24), at(0), "bitmap submenu differs from command at ({x}, {y})");
        }
    }
    let neighbor = Point::new(popup_pixel.x + 1, popup_pixel.y);
    assert_eq!(gdi.get_pixel(dc, neighbor), Ok(ColorRef::BLACK));
    click(&mut user, WM_MOUSEMOVE, popup_pixel);
    user.paint(popup_window, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, popup_pixel), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, neighbor), Ok(ColorRef::WHITE));
    click(&mut user, WM_LBUTTONUP, popup_pixel);
    assert_eq!(user.window_data(owner), Ok(42));

    click_in_bar(&mut user, bar_click);
    click(&mut user, WM_LBUTTONUP, bar_click);
    let submenu_edge = Point::new(area.right - 1, area.top + 24);
    click(&mut user, WM_MOUSEMOVE, submenu_edge);
    let tracked = user.get_capture().unwrap();
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, submenu_edge), Ok(ColorRef::BLACK));
    click(&mut user, WM_LBUTTONUP, Point::new(area.right - 1, area.bottom - 1));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.window_data(owner), Ok(43));

    click_in_bar(&mut user, bar_click);
    click(&mut user, WM_LBUTTONUP, bar_click);
    let first_popup = user.get_capture().unwrap();
    let default = user.set_class_procedure(first_popup, |user, message| {
        if matches!(message.id, WM_KEYDOWN | dcpu32_win_user::WM_PAINT) { 19 } else { user.def_window_proc(message) }
    }).unwrap();
    let escape = |window| Message::window(window, WM_KEYDOWN, 0x1b, 0);
    assert_eq!(user.dispatch_message(escape(first_popup)), Ok(0));
    assert_eq!(user.get_capture(), None);
    click_in_bar(&mut user, bar_click);
    click(&mut user, WM_LBUTTONUP, bar_click);
    let replacement = user.get_capture().unwrap();
    assert_eq!(user.dispatch_message_on_display(Message::window(replacement, dcpu32_win_user::WM_PAINT, 0, 0), &mut gdi, dc), Ok(19));
    assert!(user.get_update_rect(replacement).unwrap().is_some());
    assert_eq!(user.dispatch_message_on_display(escape(replacement), &mut gdi, dc), Ok(19));
    assert_eq!(user.get_capture(), Some(replacement));
    user.set_class_procedure(replacement, default).unwrap();
    assert_eq!(user.call_window_proc(default, escape(replacement)), 0);
    assert_eq!(user.get_capture(), None);

    user.set_menu(owner, None).unwrap();
    user.destroy_menu(root).unwrap();
    assert_eq!(gdi.delete_packed_bitmap(handle).unwrap()[0], 0x80);
}

#[test]
fn grayed_menu_uses_a_transparent_checker_mask_for_text_and_bitmaps() {
    let mut user = User::new(80, 60);
    let owner = make_window(&mut user, User::def_window_proc);
    let mut pixels = [0; 80 * 60];
    let mut bits = [0x20, 0, 0x10, 0];
    let mut workspace = [0; 128];
    let mut small = [0; 2];
    let mut gdi = Gdi::new();
    let display = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, display).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    assert!(gdi.replace_mono_workspace(Some(&mut workspace)).is_none());
    let bitmap = gdi.create_packed_bitmap(4, 2, 1, 1, &mut bits).unwrap();
    let image = MenuBitmap::new(&gdi, bitmap).unwrap();
    let bg = ColorRef::rgb(110, 150, 195);
    let ink = ColorRef::rgb(70, 31, 14);
    user.set_sys_colors(&[(COLOR_MENU, bg), (COLOR_MENUTEXT, ink)]).unwrap();
    let menu = user.create_menu().unwrap();
    for item in [make_item(MenuItemKind::Command(10), b"A"), make_item(MenuItemKind::BitmapCommand(20, image), b"")] {
        user.change_menu(menu, MenuChange::Append(item)).unwrap();
    }
    user.set_menu(owner, Some(menu)).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    let mut solid = [[false; 18]; 17];
    for (y, row) in solid.iter_mut().enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            *pixel = gdi.get_pixel(dc, Point::new(x as i32, y as i32)) == Ok(ink);
        }
    }
    assert!(solid.iter().flatten().any(|pixel| *pixel));
    let combined = MF_GRAYED | MF_DISABLED;
    user.menu_item_state(menu, 10, combined, combined).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    for (y, row) in solid.iter().enumerate() {
        for (x, &black) in row.iter().enumerate() {
            assert_eq!(gdi.get_pixel(dc, Point::new(x as i32, y as i32)), Ok(if black { ink } else { bg }));
        }
    }
    user.enable_menu_item(menu, MenuSelector::Command(10), MenuAvailability::Grayed).unwrap();
    user.enable_menu_item(menu, MenuSelector::Command(20), MenuAvailability::Grayed).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    for (y, row) in solid.into_iter().enumerate() {
        for (x, black) in row.into_iter().enumerate() {
            let expected = if black && (x + y) % 2 == 0 { ink } else { bg };
            assert_eq!(gdi.get_pixel(dc, Point::new(x as i32, y as i32)), Ok(expected));
        }
    }
    for (y, row) in [[ink, bg, bg, bg], [bg, ink, bg, bg]].into_iter().enumerate() {
        for (x, color) in row.into_iter().enumerate() {
            assert_eq!(gdi.get_pixel(dc, Point::new(34 + x as i32, y as i32)), Ok(color));
        }
    }
    let first = MenuSelector::Position(0);
    for _ in 0..2 {
        user.hilite_menu_item_on_display(owner, menu, first, true, &mut gdi, dc).unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::rgb(145, 105, 60)));
        assert_eq!(gdi.get_pixel(dc, Point::new(34, 0)), Ok(ink));
    }
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::rgb(145, 105, 60)));
    user.hilite_menu_item_on_display(owner, menu, first, false, &mut gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(bg));

    let detached = user.create_menu().unwrap();
    user.change_menu(detached, MenuChange::Append(make_item(MenuItemKind::Command(10), b"A"))).unwrap();
    user.change_menu(detached, MenuChange::Append(make_item(MenuItemKind::Separator, b""))).unwrap();
    let command = MenuSelector::Command(10);
    for _ in 0..2 {
        assert_eq!(user.hilite_menu_item_on_display(owner, detached, command, true, &mut gdi, dc), Ok(true));
        assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::rgb(145, 105, 60)));
    }
    assert_eq!(user.hilite_menu_item_on_display(owner, detached, command, false, &mut gdi, dc), Ok(false));
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(bg));
    assert_eq!(user.menu_item_state(menu, 10, 0, MF_HILITE), Ok(0));
    assert_eq!(user.hilite_menu_item(owner, detached, MenuSelector::Position(1), true), Ok(true));
    assert_eq!(user.menu_item_state(detached, 1, MF_BYPOSITION, MF_HILITE), Ok(MF_HILITE));
    user.destroy_menu(detached).unwrap();

    // USER.352 skips a bitmap that GDI cannot select and completes the item.
    let other = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(other, bitmap).unwrap();
    for state in [MenuAvailability::Grayed, MenuAvailability::Enabled] {
        user.enable_menu_item(menu, MenuSelector::Command(20), state).unwrap();
        user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(34, 0)), Ok(bg));
    }
    gdi.delete_dc(other).unwrap();
    user.enable_menu_item(menu, MenuSelector::Command(20), MenuAvailability::Grayed).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(34, 0)), Ok(ink));
    assert_eq!(gdi.replace_mono_workspace(Some(&mut small)).unwrap().len(), 128);
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 0)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.replace_mono_workspace(None).unwrap().len(), 2);
}

#[test]
fn popup_checkmark_is_independent_of_gray_text_and_inverts_with_the_row() {
    let mut user = User::new(80, 60);
    let owner = make_window(&mut user, User::def_window_proc);
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"File")))
        .unwrap();
    user.change_menu(popup, MenuChange::Append(make_item(MenuItemKind::Command(42), b"Save")))
        .unwrap();
    user.set_menu(owner, Some(root)).unwrap();

    let mut workspace = [0; 256];
    let mut gdi = Gdi::new();
    assert!(gdi.replace_mono_workspace(Some(&mut workspace)).is_none());
    let mut pixels = [0; 80 * 60];
    let display = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, display).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let background = ColorRef::rgb(221, 193, 145);
    let ink = ColorRef::rgb(32, 48, 64);
    user.set_sys_colors(&[(COLOR_MENU, background), (COLOR_MENUTEXT, ink)]).unwrap();

    let anchor = Point::new(7, 5);
    click_in_bar(&mut user, anchor);
    click(&mut user, WM_LBUTTONUP, anchor);
    let tracked = user.get_capture().unwrap();
    let rect = user.get_window_rect(tracked).unwrap();
    let tip = Point::new(rect.left + 12, rect.top + 1);
    let bend = Point::new(rect.left + 7, rect.top + 10);
    let point_between = Point::new(rect.left + 8, rect.top + 9);
    let command = MenuSelector::Command(42);
    user.enable_menu_item(root, command, MenuAvailability::Grayed).unwrap();
    assert_eq!(user.check_menu_item(root, command, true), Ok(false));
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, tip), Ok(ink));
    assert_eq!(gdi.get_pixel(dc, bend), Ok(ink));
    assert_eq!(gdi.get_pixel(dc, point_between), Ok(ink));

    for enabled in [true, true, false] {
        assert_eq!(user.hilite_menu_item_on_display(tracked, popup, command, enabled, &mut gdi, dc), Ok(enabled));
        let color = if enabled { ColorRef::rgb(223, 207, 191) } else { ink };
        assert_eq!(gdi.get_pixel(dc, tip), Ok(color));
    }
    click(&mut user, WM_MOUSEMOVE, tip);
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, tip), Ok(ColorRef::rgb(223, 207, 191)));
    assert_eq!(gdi.get_pixel(dc, bend), Ok(ColorRef::rgb(223, 207, 191)));
    assert_eq!(user.check_menu_item(root, command, false), Ok(true));
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, tip), Ok(ColorRef::rgb(34, 62, 110)));
    assert_eq!(gdi.get_pixel(dc, bend), Ok(ColorRef::rgb(34, 62, 110)));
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
    let frame = ColorRef::rgb(104, 51, 22);
    user.set_sys_colors(&[(COLOR_WINDOWFRAME, frame)]).unwrap();
    user.paint(popup, &mut gdi, dc, |_, _, _| panic!("USER draws its menu"))
        .unwrap();
    let bounds = user.get_window_rect(popup).unwrap();
    assert_eq!(bounds.bottom - bounds.top, 3 * 18 + 16);
    let separator_y = bounds.top + 2 * 18 + 8;
    for x in bounds.left..bounds.right {
        assert_eq!(gdi.get_pixel(dc, Point::new(x, separator_y - 1)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(x, separator_y)), Ok(frame));
        assert_eq!(gdi.get_pixel(dc, Point::new(x, separator_y + 1)), Ok(ColorRef::WHITE));
    }
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::WHITE));
    click(&mut user, WM_MOUSEMOVE, sample);
    user.paint(popup, &mut gdi, dc, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::BLACK));
    click(&mut user, WM_LBUTTONUP, Point::new(60, 45)); // Grayed.
    click(&mut user, WM_LBUTTONUP, Point::new(60, separator_y + 7)); // Last pixel of separator.
    assert_eq!(user.window_data(owner), Ok(200));
    assert_eq!(user.get_capture(), Some(popup));
    click(&mut user, WM_LBUTTONUP, Point::new(60, separator_y + 8)); // First pixel of Exit.
    assert_eq!(user.window_data(owner), Ok(2));
    assert!(!user.is_window(popup));
    assert_eq!(user.window_from_point(sample), Some(behind));
    user.paint(behind, &mut gdi, dc, |gdi, dc, paint| {
        gdi.pat_blt(dc, paint.rect, Rop3::WHITENESS)
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::WHITE));
    let menu = user.get_sub_menu(root, 0).unwrap().unwrap();
    for command in [1, 3, 2] {
        user.change_menu(menu, MenuChange::Delete(MenuSelector::Command(command))).unwrap();
    }
    click_in_bar(&mut user, Point::new(5, 5));
    let only_separator = user.get_window_rect(user.get_capture().unwrap()).unwrap();
    assert_eq!(only_separator.right - only_separator.left, 16);
    assert_eq!(only_separator.bottom - only_separator.top, 16);
}

#[test]
fn menu_tracking_filter_can_consume_and_rewrite_keys() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, User::def_window_proc);
    let menu = user.load_menu(&Resources::parse(MODULE).unwrap(), MENU_ID).unwrap().unwrap();
    user.set_menu(owner, Some(menu)).unwrap();
    user.set_focus(Some(owner)).unwrap();
    click_in_bar(&mut user, Point::new(5, 5));
    let popup = user.get_capture().unwrap();
    user.set_windows_hook(WH_MSGFILTER, Some(|_, message, code| {
        assert_eq!((code, message.id), (MSGF_MENU, WM_KEYDOWN));
        if message.wparam == 0x1b {
            return true;
        }
        assert_eq!(message.wparam, 0x58);
        message.wparam = 0x1b;
        false
    })).unwrap();
    key(&mut user, 0x1b);
    assert_eq!(user.get_capture(), Some(popup));
    key(&mut user, 0x58);
    assert_eq!(user.get_capture(), None);
    assert!(!user.is_window(popup));
}

#[test]
fn system_character_opens_the_menu_through_the_window_system_command() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        let window = message.window.unwrap();
        if message.id == WM_SYSCOMMAND && message.wparam == SC_KEYMENU {
            if message.lparam == i32::from(b'v') {
                user.set_window_data(window, 0xfeed).unwrap();
                return 0;
            }
            user.set_window_data(window, message.lparam as u32).unwrap();
        }
        if message.id == WM_COMMAND {
            user.set_window_data(window, message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    });
    user.move_window(owner, Rect::new(0, 0, 130, 100)).unwrap();
    user.set_system_menu_enabled(owner, true).unwrap();
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    user.change_menu(popup, MenuChange::Append(make_item(MenuItemKind::Command(10), b"Open"))).unwrap();
    for (kind, label) in [
        (MenuItemKind::Popup(popup), &b"File"[..]),
        (MenuItemKind::Command(20), &b"Done"[..]),
        (MenuItemKind::Popup(user.create_menu().unwrap()), &b"Veto"[..]),
    ] {
        user.change_menu(root, MenuChange::Append(make_item(kind, label))).unwrap();
    }
    user.set_menu(owner, Some(root)).unwrap();
    for (character, context, expected) in [(b'f', 0, 0), (b'v', 1 << 29, 0xfeed)] {
        user.send_message(owner, WM_SYSCHAR, u32::from(character), context).unwrap();
        assert_eq!(user.get_capture(), None);
        assert_eq!(user.window_data(owner), Ok(expected));
    }
    for character in [b'f', b' '] {
        user.send_message(owner, WM_SYSCHAR, u32::from(character), 1 << 29).unwrap();
        assert_eq!(user.window_data(owner), Ok(u32::from(character)));
        assert!(user.get_capture().is_some_and(|window| window != owner));
        key(&mut user, 0x1b);
        assert_eq!(user.get_capture(), None);
    }
    user.send_message(owner, WM_SYSCHAR, u32::from(b'd'), 1 << 29).unwrap();
    assert_eq!(user.get_capture(), Some(owner));
    assert_eq!(user.window_data(owner), Ok(u32::from(b'd')));
    key(&mut user, 0x0d);
    assert_eq!(user.window_data(owner), Ok(20));
}

#[test]
fn oem_virtual_keys_convert_and_route_through_menu_tracking() {
    let actions = [
        (0x03, 0x001b), (0x12, 0x4d01), (0x1b, 0x001b), (0x25, 0x4b00),
        (0x26, 0x4800), (0x27, 0x4d00), (0x28, 0x5000),
    ];
    for key in 0..=u32::from(u16::MAX) {
        let expected = actions.iter().find(|&&(vk, _)| vk == key).map_or(0, |&(_, action)| action);
        assert_eq!(vk_convert(key), expected);
    }
    assert_eq!(vk_convert(0x1_0012), 0);

    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    });
    let bar = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    user.change_menu(bar, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"File"))).unwrap();
    for (command, label) in [(11, &b"First"[..]), (22, &b"Second"[..])] {
        user.change_menu(popup, MenuChange::Append(make_item(MenuItemKind::Command(command), label))).unwrap();
    }
    user.set_menu(owner, Some(bar)).unwrap();
    let post = |user: &mut User, key, pressed, id| {
        user.post_key(key, pressed).unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.id, id);
        assert_eq!(message.window, user.get_capture());
        user.dispatch_message(message).unwrap();
    };

    click_in_bar(&mut user, Point::new(5, 5));
    let tracked = user.get_capture().unwrap();
    post(&mut user, 0x12, true, WM_SYSKEYDOWN);
    assert_eq!(user.get_capture(), Some(tracked));
    post(&mut user, 0x12, false, WM_SYSKEYUP);
    assert_eq!(user.get_capture(), Some(tracked));
    assert_eq!(user.window_data(owner), Ok(0));
    post(&mut user, 0x12, true, WM_SYSKEYDOWN);
    post(&mut user, 0x26, true, WM_SYSKEYDOWN);
    assert_eq!(user.get_capture(), Some(tracked));
    post(&mut user, 0x12, false, WM_SYSKEYUP);
    assert_eq!(user.window_data(owner), Ok(22));
    assert_eq!(user.get_capture(), None);

    click_in_bar(&mut user, Point::new(5, 5));
    key(&mut user, 0x28);
    key(&mut user, 0x03);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.window_data(owner), Ok(22));
}

#[test]
fn menu_initials_cycle_past_the_current_item_and_wait_for_enter() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    });
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"File"))).unwrap();
    for (command, label) in [(11, &b"  Alpha"[..]), (22, &b"Again"[..]), (33, &b"Also"[..])] {
        let mut item = make_item(MenuItemKind::Command(command), label);
        if command == 22 {
            item.availability = MenuAvailability::Disabled;
        }
        user.change_menu(popup, MenuChange::Append(item)).unwrap();
    }
    user.set_menu(owner, Some(root)).unwrap();

    click_in_bar(&mut user, Point::new(5, 5));
    let tracked = user.get_capture().unwrap();
    let typed = |user: &mut User, id, key| {
        user.dispatch_message(Message::window(tracked, id, key, 0)).unwrap();
    };
    typed(&mut user, WM_CHAR, u32::from(b'a'));
    typed(&mut user, WM_SYSCHAR, u32::from(b'A'));
    key(&mut user, 0x0d);
    assert_eq!(user.get_capture(), Some(tracked));
    assert_eq!(user.window_data(owner), Ok(0));
    typed(&mut user, WM_CHAR, u32::from(b'a'));
    typed(&mut user, WM_CHAR, 0x161);
    key(&mut user, 0x0d);
    assert_eq!(user.window_data(owner), Ok(33));
    assert_eq!(user.get_capture(), None);

    click_in_bar(&mut user, Point::new(5, 5));
    let tracked = user.get_capture().unwrap();
    for _ in 0..4 {
        user.dispatch_message(Message::window(tracked, WM_CHAR, u32::from(b'a'), 0)).unwrap();
    }
    key(&mut user, 0x0d);
    assert_eq!(user.window_data(owner), Ok(11));
}

#[test]
fn tracking_switches_between_the_system_box_and_application_menu() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        let window = message.window.unwrap();
        let count = user.window_data(window).unwrap();
        let value = match message.id {
            WM_INITMENU => count + 100,
            WM_INITMENUPOPUP => count + if message.lparam == 1 << 16 { 10 } else {
                assert_eq!(message.lparam, 0);
                1
            },
            WM_SYSCOMMAND if message.wparam == SC_CLOSE => {
                assert_eq!(user.get_capture(), None);
                message.wparam
            }
            WM_COMMAND => panic!("a system menu command must use WM_SYSCOMMAND"),
            _ => return user.def_window_proc(message),
        };
        user.set_window_data(window, value).unwrap();
        0
    });
    user.move_window(owner, Rect::new(0, 0, 130, 100)).unwrap();
    user.set_system_menu_enabled(owner, true).unwrap();
    let root = user.create_menu().unwrap();
    let commands = user.create_menu().unwrap();
    user.change_menu(commands, MenuChange::Append(make_item(MenuItemKind::Command(10), b"P"))).unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(commands), b"A"))).unwrap();
    user.set_menu(owner, Some(root)).unwrap();

    click_in_bar(&mut user, Point::new(23, 5));
    let application = user.get_capture().unwrap();
    click(&mut user, WM_MOUSEMOVE, Point::new(5, 5));
    let system = user.get_capture().unwrap();
    assert!(!user.is_window(application));
    assert_eq!(user.window_data(owner), Ok(111));
    key(&mut user, 0x27);
    assert!(!user.is_window(system));
    assert_eq!(user.window_data(owner), Ok(112));
    key(&mut user, 0x25);
    assert_eq!(user.window_data(owner), Ok(122));
    key(&mut user, 0x26);
    key(&mut user, 0x0d);
    assert_eq!(user.window_data(owner), Ok(SC_CLOSE));
    assert!(user.is_window(owner));
}

#[test]
fn tracking_a_direct_bar_command_waits_for_confirmation() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        if message.id == WM_COMMAND {
            assert_eq!(user.get_capture(), None);
            assert_eq!(message.lparam, 0);
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    });
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    user.change_menu(popup, MenuChange::Append(make_item(MenuItemKind::Command(10), b"P"))).unwrap();
    for (kind, label) in [(MenuItemKind::Popup(popup), &b"A"[..]), (MenuItemKind::Command(20), &b"B"[..])] {
        user.change_menu(root, MenuChange::Append(make_item(kind, label))).unwrap();
    }
    user.set_menu(owner, Some(root)).unwrap();

    click_in_bar(&mut user, Point::new(5, 5));
    let tracked = user.get_capture().unwrap();
    key(&mut user, 0x27);
    assert_eq!(user.get_capture(), Some(owner));
    assert!(!user.is_window(tracked));
    assert_eq!(user.window_data(owner), Ok(0));
    key(&mut user, 0x25);
    assert_ne!(user.get_capture(), Some(owner));
    key(&mut user, 0x27);
    key(&mut user, 0x0d);
    assert_eq!(user.window_data(owner), Ok(20));
    assert!(user.is_window(owner));

    user.set_window_data(owner, 0).unwrap();
    click_in_bar(&mut user, Point::new(5, 5));
    let direct = Point::new(23, 5);
    click(&mut user, WM_MOUSEMOVE, direct);
    assert_eq!(user.get_capture(), Some(owner));
    assert_eq!(user.window_data(owner), Ok(0));
    click(&mut user, WM_LBUTTONUP, direct);
    assert_eq!(user.window_data(owner), Ok(20));
    assert_eq!(user.get_capture(), None);

    user.set_window_data(owner, 0).unwrap();
    let other = user.create_window(WindowSpec {
        class: user.find_class(b"menu").unwrap(),
        parent: None,
        rect: Rect::new(50, 0, 100, 40),
        title: b"Other",
        visible: true,
    }).unwrap();
    click_in_bar(&mut user, Point::new(5, 5));
    key(&mut user, 0x27);
    assert_eq!(user.set_capture(other), Ok(Some(owner)));
    assert_eq!(user.get_capture(), Some(other));
    assert_eq!(user.window_data(owner), Ok(0));
}

#[test]
fn menu_horizontal_keys_choose_columns_before_switching_the_bar() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    });
    let root = user.create_menu().unwrap();
    let first = user.create_menu().unwrap();
    let second = user.create_menu().unwrap();
    for (menu, label) in [(first, &b"A"[..]), (second, &b"B"[..])] {
        user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(menu), label))).unwrap();
    }
    user.change_menu(first, MenuChange::Append(make_item(MenuItemKind::Command(11), b"L"))).unwrap();
    user.change_menu_with_break(
        first,
        MenuChange::Append(make_item(MenuItemKind::Command(12), b"R")),
        MenuBreak::Divider,
    ).unwrap();
    user.change_menu(second, MenuChange::Append(make_item(MenuItemKind::Command(21), b"S"))).unwrap();
    user.set_menu(owner, Some(root)).unwrap();

    click_in_bar(&mut user, Point::new(5, 5));
    let tracked = user.get_capture().unwrap();
    key(&mut user, 0x28);
    key(&mut user, 0x27);
    assert_eq!(user.get_capture(), Some(tracked));
    key(&mut user, 0x0d);
    assert_eq!(user.window_data(owner), Ok(12));

    click_in_bar(&mut user, Point::new(5, 5));
    let tracked = user.get_capture().unwrap();
    key(&mut user, 0x28);
    key(&mut user, 0x25);
    assert_ne!(user.get_capture(), Some(tracked));
    assert!(!user.is_window(tracked));
    key(&mut user, 0x28);
    key(&mut user, 0x0d);
    assert_eq!(user.window_data(owner), Ok(21));

    user.set_window_data(owner, 0).unwrap();
    click_in_bar(&mut user, Point::new(5, 5));
    key(&mut user, 0x28);
    key(&mut user, 0x27);
    key(&mut user, 0x27);
    key(&mut user, 0x28);
    key(&mut user, 0x0d);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.window_data(owner), Ok(21));
}

#[test]
fn captured_menu_switches_to_another_bar_popup_without_reinitializing_the_bar() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        let window = message.window.unwrap();
        let previous = user.window_data(window).unwrap();
        match message.id {
            WM_INITMENU => user.set_window_data(window, previous + 100).unwrap(),
            WM_INITMENUPOPUP => user.set_window_data(window, previous + 1 + message.lparam as u32).unwrap(),
            WM_COMMAND => user.set_window_data(window, message.wparam).unwrap(),
            _ => return user.def_window_proc(message),
        };
        0
    });
    user.move_window(owner, Rect::new(0, 0, 100, 60)).unwrap();
    let bar = user.create_menu().unwrap();
    for (name, command) in [(&b"A"[..], 11), (&b"B"[..], 22), (&b"C"[..], 33)] {
        let popup = user.create_menu().unwrap();
        user.change_menu(popup, MenuChange::Append(make_item(MenuItemKind::Command(command), name))).unwrap();
        let mut item = make_item(MenuItemKind::Popup(popup), name);
        if command == 22 {
            item.availability = MenuAvailability::Disabled;
        }
        user.change_menu(bar, MenuChange::Append(item)).unwrap();
    }
    user.set_menu(owner, Some(bar)).unwrap();
    click_in_bar(&mut user, Point::new(5, 5));
    let first = user.get_capture().unwrap();
    assert_eq!(user.window_data(owner), Ok(101));
    click(&mut user, WM_MOUSEMOVE, Point::new(23, 5));
    assert_eq!(user.get_capture(), Some(first));
    click(&mut user, WM_MOUSEMOVE, Point::new(41, 5));
    let switched = user.get_capture().unwrap();
    assert_ne!(switched, first);
    assert!(!user.is_window(first));
    assert_eq!(user.window_data(owner), Ok(104));
    let bounds = user.get_window_rect(switched).unwrap();
    click(&mut user, WM_LBUTTONUP, Point::new(bounds.left + 3, bounds.top + 3));
    assert_eq!(user.window_data(owner), Ok(33));
    assert_eq!(user.get_capture(), None);
}

#[test]
fn menu_inversion_preserves_the_rightmost_pixel_of_a_full_width_bar_item() {
    let mut user = User::new(80, 60);
    let window = make_window(&mut user, User::def_window_proc);
    let menu = user.create_menu().unwrap();
    let item = MenuSelector::Position(0);
    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(10), b"Long caption"))).unwrap();
    user.set_menu(window, Some(menu)).unwrap();

    let mut pixels = [0; 80 * 60];
    let mut gdi = Gdi::new();
    let display = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, display).unwrap();
    let bounds = user.menu_bar_bounds(window).unwrap();
    gdi.fill_solid_rect(dc, bounds, ColorRef::WHITE).unwrap();
    let inside = Point::new(bounds.right - 2, bounds.top);
    let edge = Point::new(bounds.right - 1, bounds.top);
    for (enabled, color) in [(true, ColorRef::BLACK), (true, ColorRef::BLACK), (false, ColorRef::WHITE)] {
        assert_eq!(user.hilite_menu_item_on_display(window, menu, item, enabled, &mut gdi, dc), Ok(enabled));
        assert_eq!(gdi.get_pixel(dc, inside), Ok(color));
        assert_eq!(gdi.get_pixel(dc, edge), Ok(ColorRef::WHITE));
    }
}

#[test]
fn nested_system_menu_keeps_parent_open_and_releases_the_whole_cascade() {
    const COMMAND: u32 = 0xff01_0156;
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        let window = message.window.unwrap();
        match message.id {
            WM_INITMENUPOPUP => {
                user.set_window_data(window, message.lparam as u32).unwrap();
                0
            }
            WM_SYSCOMMAND if message.wparam == COMMAND => {
                assert_eq!(user.get_capture(), None);
                user.set_window_data(window, COMMAND).unwrap();
                0
            }
            _ => user.def_window_proc(message),
        }
    });
    user.set_system_menu_enabled(owner, true).unwrap();
    let system = user.get_system_menu(owner, false).unwrap().unwrap();
    let child = user.create_menu().unwrap();
    user.change_menu(child, MenuChange::Append(make_item(MenuItemKind::Command(COMMAND), b"Go"))).unwrap();
    user.change_menu(system, MenuChange::Append(make_item(MenuItemKind::Popup(child), b"More"))).unwrap();
    user.send_message(owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let parent = user.get_capture().unwrap();
    assert_eq!(user.window_data(owner), Ok(1 << 16));
    let frame = user.get_window_rect(parent).unwrap();
    let anchor = Point::new(frame.left + 3, frame.bottom - 3);
    click(&mut user, WM_MOUSEMOVE, anchor);
    key(&mut user, 0x27);
    let first = user.get_capture().unwrap();
    assert_ne!(first, parent);
    assert!(user.is_window(parent));
    assert_eq!(user.window_data(owner), Ok((1 << 16) | 5));
    assert_eq!(user.get_window_rect(first).unwrap().left, frame.right);

    let mut pixels = [0; 220 * 180];
    let mut gdi = Gdi::new();
    let display = gdi.create_bitmap(220, 180, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, display).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.paint(parent, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let row = Point::new(frame.left + 2, frame.top + 2);
    let child_edge = Point::new(frame.right, frame.top + 2);
    assert_eq!(gdi.get_pixel(dc, row), Ok(ColorRef::WHITE));
    gdi.set_pixel(dc, child_edge, ColorRef::WHITE).unwrap();
    let first_item = MenuSelector::Position(0);
    for (enabled, color) in [(true, ColorRef::BLACK), (false, ColorRef::WHITE)] {
        assert_eq!(user.hilite_menu_item_on_display(parent, child, first_item, enabled, &mut gdi, dc), Ok(enabled));
        assert_eq!(gdi.get_pixel(dc, row), Ok(color));
        assert_eq!(gdi.get_pixel(dc, child_edge), Ok(ColorRef::WHITE));
    }
    assert_eq!(user.hilite_menu_item_on_display(parent, system, first_item, true, &mut gdi, dc), Ok(true));
    assert_eq!(gdi.get_pixel(dc, row), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, child_edge), Ok(ColorRef::WHITE));
    assert_eq!(user.get_capture(), Some(first));
    user.validate_rect(parent, None).unwrap();
    assert_eq!(user.hilite_menu_item(parent, system, first_item, false), Ok(false));
    assert!(user.get_update_rect(parent).unwrap().is_some());
    user.update_window_on_display(parent, &mut gdi, dc).unwrap();
    assert_eq!(user.get_update_rect(parent), Ok(None));
    assert_eq!(gdi.get_pixel(dc, row), Ok(ColorRef::WHITE));

    key(&mut user, 0x25);
    assert_eq!(user.get_capture(), Some(parent));
    assert!(!user.is_window(first));
    click(&mut user, WM_LBUTTONUP, anchor);
    let second = user.get_capture().unwrap();
    assert_ne!(second, parent);
    let leaf = user.get_window_rect(second).unwrap();
    click(&mut user, WM_LBUTTONUP, Point::new(leaf.left + 3, leaf.top + 3));
    assert_eq!(user.window_data(owner), Ok(COMMAND));
    assert_eq!(user.get_capture(), None);
    assert!(!user.is_window(parent));
    assert!(!user.is_window(second));
}

#[test]
fn end_menu_releases_capture_without_an_open_popup() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, |user, message| {
        assert_ne!(message.id, WM_COMMAND);
        assert_ne!(message.id, WM_SYSCOMMAND);
        user.def_window_proc(message)
    });
    assert_eq!(user.set_capture(owner), Ok(None));
    assert!(!user.end_menu());
    assert_eq!(user.get_capture(), None);
    assert!(user.is_window(owner));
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
fn child_system_menu_sends_close_without_initializing_the_window_menu() {
    let mut user = User::new(220, 180);
    let parent = make_window(&mut user, User::def_window_proc);
    let class = user.register_class(b"child menu", Class {
        procedure: |user, message| {
            let window = message.window.unwrap();
            match message.id {
                WM_INITMENU | WM_INITMENUPOPUP => panic!("child menu sent an init notification"),
                WM_CLOSE if user.window_data(window) == Ok(0) => {
                    user.set_window_data(window, 1).unwrap();
                    return 0;
                }
                _ => {}
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let child = user.create_window(WindowSpec {
        class,
        parent: Some(parent),
        rect: Rect::new(2, 2, 38, 29),
        title: b"Child",
        visible: true,
    }).unwrap();
    user.set_system_menu_enabled(child, true).unwrap();
    let system = user.get_system_menu(child, false).unwrap().unwrap();
    user.change_menu(system, MenuChange::Delete(MenuSelector::Command(SC_CLOSE)))
        .unwrap();
    for remains_open in [true, false] {
        user.send_message(child, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
        assert!(user.get_capture().is_some());
        key(&mut user, 0x28);
        key(&mut user, 0x0d);
        assert_eq!(user.get_capture(), None);
        assert_eq!(user.is_window(child), remains_open);
    }
    assert!(user.is_window(parent));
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
fn erasing_a_partially_covered_caret_preserves_the_open_menu_pixels() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, User::def_window_proc);
    user.move_window(owner, Rect::new(0, 0, 180, 120)).unwrap();
    user.set_system_menu_enabled(owner, true).unwrap();
    let menu_color = ColorRef::rgb(10, 30, 180);
    user.set_sys_colors(&[(COLOR_MENU, menu_color)]).unwrap();
    assert!(!user.any_popup());
    click_in_bar(&mut user, Point::new(3, 5));
    assert!(user.any_popup());
    let bounds = user.get_window_rect(user.get_capture().unwrap()).unwrap();
    assert!(user.end_menu());
    assert!(!user.any_popup());
    let inside = Point::new(bounds.right - 1, bounds.top + 6);
    let outside = Point::new(bounds.right, inside.y);

    let mut pixels = [0; 220 * 180];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(220, 180, &mut pixels).unwrap();
    let display = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(display, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(display, font).unwrap();
    user.set_focus(Some(owner)).unwrap();
    user.create_caret(owner, CaretShape::Solid { width: 2, height: 1 }, &gdi).unwrap();
    user.set_caret_pos(user.screen_to_client(owner, inside).unwrap()).unwrap();
    assert!(user.show_caret(Some(owner)));
    let client = user.get_client_rect(owner).unwrap();
    let draw = |gdi: &mut Gdi<'_>, dc, _: &Paint| gdi.pat_blt(dc, client, Rop3::BLACKNESS);
    user.paint(owner, &mut gdi, display, draw).unwrap();
    assert_eq!(gdi.get_pixel(display, inside), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::WHITE));

    click_in_bar(&mut user, Point::new(3, 5));
    user.paint(user.get_capture().unwrap(), &mut gdi, display, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(display, inside), Ok(menu_color));
    assert!(user.hide_caret(Some(owner)).unwrap());
    user.paint(owner, &mut gdi, display, draw).unwrap();
    assert_eq!(gdi.get_pixel(display, inside), Ok(menu_color));
    assert_eq!(gdi.get_pixel(display, outside), Ok(ColorRef::BLACK));

    assert!(user.end_menu());
    user.paint(owner, &mut gdi, display, draw).unwrap();
    assert_eq!(gdi.get_pixel(display, inside), Ok(ColorRef::BLACK));
}

#[test]
fn zoom_from_a_painted_system_menu_preserves_pixels_outside_popup() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, User::def_window_proc);
    let normal = Rect::new(18, 20, 180, 120);
    user.move_window(owner, normal).unwrap();
    user.set_system_menu_enabled(owner, true).unwrap();
    user.set_window_procedure_on_display(owner, Some(User::def_window_proc_on_display)).unwrap();
    let menu_pixel = ColorRef::rgb(10, 30, 180);
    user.set_sys_colors(&[(COLOR_MENU, menu_pixel)]).unwrap();
    let pending = Rect::new(102, 24, 105, 26);
    user.validate_rect(owner, None).unwrap();
    user.invalidate_rect(owner, Some(pending), true).unwrap();

    let mut pixels = [0; 220 * 180];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(220, 180, &mut pixels).unwrap();
    let display = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(display, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(display, font).unwrap();
    let sample = Point::new(125, 6);
    let covered = Point::new(5, 6);
    let old_sample = user.client_to_screen(owner, sample).unwrap();
    let old_covered = user.client_to_screen(owner, covered).unwrap();
    gdi.set_pixel(display, old_sample, ColorRef::WHITE).unwrap();
    click_in_bar(&mut user, Point::new(normal.left + 3, normal.top + 5));
    let popup = user.get_capture().unwrap();
    let bounds = user.get_window_rect(popup).unwrap();
    assert!(bounds.contains(old_covered));
    assert!(!bounds.contains(old_sample));
    assert_eq!(user.get_update_rect(owner), Ok(Some(pending)));

    user.paint(popup, &mut gdi, display, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(display, old_covered), Ok(menu_pixel));
    let zoom = Point::new(bounds.left + 3, bounds.top + (bounds.bottom - bounds.top) * 7 / 10);
    user.post_mouse(WM_LBUTTONUP, zoom, 0).unwrap();
    let release = user.peek_message(MessageFilter {
        window: Some(popup), range: Some((WM_LBUTTONUP, WM_LBUTTONUP)),
    }, true).unwrap();
    user.dispatch_message_on_display(release, &mut gdi, display).unwrap();
    assert!(user.is_fullscreen(owner));
    assert!(!user.is_window(popup));
    assert_eq!(gdi.get_pixel(display, user.client_to_screen(owner, sample).unwrap()), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(display, user.client_to_screen(owner, covered).unwrap()), Ok(ColorRef::BLACK));
}

#[test]
fn display_dispatch_delivers_system_commands_before_the_default_action() {
    let mut user = User::new(220, 180);
    let owner = make_window(&mut user, User::def_window_proc);
    let normal = Rect::new(18, 20, 78, 80);
    user.move_window(owner, normal).unwrap();
    user.set_system_menu_enabled(owner, true).unwrap();
    user.set_window_procedure_on_display(owner, Some(|user, message, gdi, dc| {
        let window = message.window.unwrap();
        let zoom = message.id == WM_SYSCOMMAND && message.wparam == SC_ZOOM;
        if zoom && user.window_data(window) == Ok(0) {
            assert_eq!(user.get_capture(), None);
            user.set_window_data(window, 1).unwrap();
            return 42;
        }
        let result = user.def_window_proc_on_display(message, gdi, dc);
        if zoom {
            assert!(user.is_fullscreen(window));
        }
        result
    })).unwrap();

    let mut pixels = [0; 220 * 180];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(220, 180, &mut pixels).unwrap();
    let display = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(display, bitmap).unwrap();
    click_in_bar(&mut user, Point::new(normal.left + 3, normal.top + 5));
    let popup = user.get_capture().unwrap();
    let popup_rect = user.get_window_rect(popup).unwrap();
    let zoom_cell = Point::new(popup_rect.left + 3, popup_rect.top + (popup_rect.bottom - popup_rect.top) * 7 / 10);
    user.post_mouse(WM_LBUTTONUP, zoom_cell, 0).unwrap();
    let release = user.peek_message(MessageFilter {
        window: Some(popup), range: Some((WM_LBUTTONUP, WM_LBUTTONUP)),
    }, true).unwrap();
    user.dispatch_message_on_display(release, &mut gdi, display).unwrap();
    assert_eq!(user.window_data(owner), Ok(1));
    assert_eq!(user.get_window_rect(owner), Ok(normal));
    assert!(!user.is_window(popup));

    let sample = Point::new(5, 6);
    let old = user.client_to_screen(owner, sample).unwrap();
    user.validate_rect(owner, Some(Rect::new(5, 6, 6, 7))).unwrap();
    gdi.set_pixel(display, old, ColorRef::WHITE).unwrap();
    let zoom = Message::window(owner, WM_SYSCOMMAND, SC_ZOOM, 0);
    assert_eq!(user.dispatch_message_on_display(zoom, &mut gdi, display), Ok(0));
    let new = user.client_to_screen(owner, sample).unwrap();
    assert_ne!(new, old);
    assert_eq!(gdi.get_pixel(display, new), Ok(ColorRef::WHITE));

    user.set_window_procedure(owner, |_, _| 19).unwrap();
    assert_eq!(user.dispatch_message_on_display(zoom, &mut gdi, display), Ok(19));
    assert!(user.is_fullscreen(owner));
}

#[test]
fn system_menu_applies_window_state_before_application_initialization() {
    let mut user = User::new(220, 180);
    let class = user.register_class(b"popup commands", Class {
        procedure: |user, message| {
            if message.id == WM_INITMENU {
                let window = message.window.unwrap();
                let menu = user.get_system_menu(window, false).unwrap().unwrap();
                let grayed = |user: &User, command| {
                    user.menu_item(menu, MenuSelector::Command(command))
                        .unwrap().availability == MenuAvailability::Grayed
                };
                assert!(grayed(user, SC_ICON));
                assert!(grayed(user, SC_ZOOM));
                let modal = user.get_sys_modal_window().is_some();
                let size_box = user.get_window_long(window, GWL_STYLE).unwrap() & WS_SIZEBOX != 0;
                assert_eq!(grayed(user, SC_SIZE), modal || !size_box);
                assert_eq!(grayed(user, SC_MOVE), modal);
                assert!(!grayed(user, SC_CLOSE));
                user.enable_menu_item(menu, MenuSelector::Command(SC_ICON), MenuAvailability::Enabled)
                    .unwrap();
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let popup = user.create_popup_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(10, 10, 100, 70),
        title: b"Popup",
        visible: true,
    }, None).unwrap();
    user.set_system_menu_enabled(popup, true).unwrap();
    let menu = user.get_system_menu(popup, false).unwrap().unwrap();
    for (size_box, modal) in [(false, false), (true, false), (true, true), (true, false)] {
        let style = user.get_window_long(popup, GWL_STYLE).unwrap();
        user.set_window_long(popup, GWL_STYLE, (style & !WS_SIZEBOX) | if size_box { WS_SIZEBOX } else { 0 })
            .unwrap();
        user.set_sys_modal_window(modal.then_some(popup)).unwrap();
        user.send_message(popup, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
        assert_eq!(
            user.menu_item(menu, MenuSelector::Command(SC_ICON)).unwrap().availability,
            MenuAvailability::Enabled,
        );
        assert!(user.end_menu());
    }
}

#[test]
fn system_menu_distinguishes_a_single_tile_from_a_single_ordinary_window() {
    let mut user = User::new(220, 180);
    let class = user.register_class(b"tiled system menu", Class {
        procedure: User::def_window_proc,
    }).unwrap();
    let create = |user: &mut User| user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 80, 60),
        title: b"Tile",
        visible: false,
    }).unwrap();
    let first = create(&mut user);
    user.show_window_mode(first, ShowWindowMode::Column(TileColumn::Rightmost)).unwrap();
    user.set_system_menu_enabled(first, true).unwrap();
    let menu = user.get_system_menu(first, false).unwrap().unwrap();
    let check = |user: &mut User, size, move_and_icon| {
        user.send_message(first, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
        for (command, expected) in [(SC_SIZE, size), (SC_MOVE, move_and_icon), (SC_ICON, move_and_icon)] {
            assert_eq!(user.menu_item(menu, MenuSelector::Command(command)).unwrap().availability, expected);
        }
        assert!(user.end_menu());
    };
    use MenuAvailability::{Enabled, Grayed};
    check(&mut user, Grayed, Grayed);
    let second = create(&mut user);
    check(&mut user, Grayed, Enabled);
    user.show_window_mode(second, ShowWindowMode::Column(TileColumn::NewRightmost)).unwrap();
    check(&mut user, Enabled, Enabled);
    user.close_window(second).unwrap();
    assert!(user.is_iconic(second));
    check(&mut user, Grayed, Enabled);
    user.destroy_window(second).unwrap();
    check(&mut user, Grayed, Grayed);

    std::thread_local! {
        static SESSION: core::cell::Cell<(u32, u32)> = const { core::cell::Cell::new((1, 2)) };
    }
    let mut user = user.with_session_layout_counts(|_| Ok(SESSION.get()));
    check(&mut user, Grayed, Enabled);
    SESSION.set((2, 2));
    check(&mut user, Enabled, Enabled);
    SESSION.set((1, 1));
    check(&mut user, Grayed, Grayed);
}

#[test]
fn system_menu_recalculates_move_and_size_for_fullscreen_and_iconic_windows() {
    let mut user = User::new(220, 180);
    let window = make_window(&mut user, User::def_window_proc);
    user.set_system_menu_enabled(window, true).unwrap();
    let menu = user.get_system_menu(window, false).unwrap().unwrap();
    let availability = |user: &User, command| {
        user.menu_item(menu, MenuSelector::Command(command)).unwrap().availability
    };

    user.show_window_mode(window, ShowWindowMode::Fullscreen).unwrap();
    assert!(user.is_fullscreen(window));
    user.send_message(window, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    assert_eq!(availability(&user, SC_SIZE), MenuAvailability::Grayed);
    assert_eq!(availability(&user, SC_MOVE), MenuAvailability::Grayed);
    assert_eq!(availability(&user, SC_ZOOM), MenuAvailability::Enabled);
    assert!(user.end_menu());
    user.send_message(window, WM_SYSCOMMAND, SC_ZOOM, 0).unwrap();

    user.close_window(window).unwrap();
    assert!(user.is_iconic(window));
    user.send_message(window, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    assert_eq!(availability(&user, SC_SIZE), MenuAvailability::Grayed);
    assert_eq!(availability(&user, SC_MOVE), MenuAvailability::Enabled);
}

#[test]
fn top_level_system_menu_uses_a_shared_default_until_a_copy_is_requested() {
    let mut user = User::new(220, 180);
    let record = |user: &mut User, message: Message| {
        let window = message.window.unwrap();
        if message.id == WM_INITMENU {
            user.set_window_data(window, message.wparam).unwrap();
        }
        if message.id == WM_INITMENUPOPUP {
            let root = MenuHandle::from_raw(user.window_data(window).unwrap());
            assert_ne!(root.raw(), message.wparam);
            assert_eq!(user.get_sub_menu(root, 0), Ok(Some(MenuHandle::from_raw(message.wparam))));
        }
        user.def_window_proc(message)
    };
    let first = make_window(&mut user, record);
    let second = user.create_window(WindowSpec {
        class: user.find_class(b"menu").unwrap(),
        parent: None,
        rect: Rect::new(50, 0, 100, 40),
        title: b"Second",
        visible: true,
    }).unwrap();
    for window in [first, second] {
        user.set_system_menu_enabled(window, true).unwrap();
        user.send_message(window, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
        assert!(user.end_menu());
    }
    let default = MenuHandle::from_raw(user.window_data(first).unwrap());
    assert_eq!(user.window_data(second), Ok(default.raw()));
    let default_popup = user.get_sub_menu(default, 0).unwrap().unwrap();
    assert_ne!(default_popup, default);
    let copy = user.get_system_menu(first, false).unwrap().unwrap();
    assert_ne!(copy, default_popup);
    user.send_message(first, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let copy_root = MenuHandle::from_raw(user.window_data(first).unwrap());
    assert_ne!(copy_root, default);
    assert_eq!(user.get_sub_menu(copy_root, 0), Ok(Some(copy)));
    assert_eq!(user.get_system_menu(first, true), Ok(None));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_sub_menu(copy_root, 0), Err(Error::InvalidMenu));
    assert_eq!(user.get_sub_menu(default, 0), Ok(Some(default_popup)));
    user.send_message(first, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    assert_eq!(user.window_data(first), Ok(default.raw()));
    assert!(user.end_menu());

    let mut peer = User::new(220, 180);
    peer.create_menu().unwrap();
    peer.create_menu().unwrap();
    let window = make_window(&mut peer, record);
    peer.set_system_menu_enabled(window, true).unwrap();
    peer.send_message(window, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    assert_eq!(peer.window_data(window), Ok(default.raw()));
    assert_eq!(peer.get_sub_menu(default, 0), Ok(Some(default_popup)));
    assert!(peer.end_menu());
}

#[test]
fn menu_tree_transfer_preserves_wide_ids_and_reclaims_truncated_trees() {
    let mut sender = User::new(220, 180);
    let menu = sender.create_menu().unwrap();
    let submenu = sender.create_menu().unwrap();
    let empty = sender.create_menu().unwrap();
    let wide_id = 0xff01_0156;
    sender.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Popup(submenu), b"Tools"))).unwrap();
    sender.change_menu_with_break(submenu, MenuChange::Append(MenuItem {
        kind: MenuItemKind::Command(wide_id),
        label: b"Command",
        availability: MenuAvailability::Grayed,
        checked: true,
    }), MenuBreak::Divider).unwrap();
    sender.change_menu(submenu, MenuChange::Append(make_item(MenuItemKind::SeparatorWithId(0xff00_0156), b""))).unwrap();
    sender.change_menu(submenu, MenuChange::Append(make_item(MenuItemKind::Popup(empty), b"Empty"))).unwrap();

    let mut bytes = [0; 256];
    let len = sender.encode_menu_tree(menu, &mut bytes).unwrap();
    assert_eq!(sender.encode_menu_tree(menu, &mut [0; 1]), Err(Error::Capacity));
    let mut receiver = User::new(220, 180);
    let unrelated = receiver.create_menu().unwrap();
    for end in 0..len {
        assert_eq!(receiver.decode_menu_tree(&bytes[..end]), Err(Error::InvalidParameter));
    }
    assert_eq!(receiver.decode_menu_tree(&bytes[..len + 1]), Err(Error::InvalidParameter));
    let imported = receiver.decode_menu_tree(&bytes[..len]).unwrap();
    let child = receiver.get_sub_menu(imported, 0).unwrap().unwrap();
    assert_ne!(imported, menu);
    assert_ne!(child, submenu);
    assert_eq!(receiver.menu_item(child, MenuSelector::Position(0)), Ok(MenuItem {
        kind: MenuItemKind::Command(wide_id),
        label: b"Command",
        availability: MenuAvailability::Grayed,
        checked: true,
    }));
    assert_eq!(receiver.menu_item(child, MenuSelector::Position(1)).unwrap().kind, MenuItemKind::SeparatorWithId(0xff00_0156));
    let empty = receiver.get_sub_menu(child, 2).unwrap().unwrap();
    assert_eq!(receiver.menu_item(empty, MenuSelector::Position(0)), Err(Error::InvalidParameter));
    let mut roundtrip = [0; 256];
    assert_eq!(receiver.encode_menu_tree(imported, &mut roundtrip), Ok(len));
    assert_eq!(&roundtrip[..len], &bytes[..len]);
    receiver.destroy_menu(imported).unwrap();
    receiver.destroy_menu(unrelated).unwrap();
}

#[test]
fn shared_system_menu_reloads_inserted_commands_without_changing_window_copy() {
    use core::cell::{Cell, RefCell};

    std::thread_local! {
        static ORDER: Cell<SystemMenuOrder> = const { Cell::new([None; SYSTEM_MENU_MAX_ITEMS]) };
        static FLAGS: Cell<[u32; SYSTEM_MENU_FLAG_COUNT]> = const { Cell::new([0; SYSTEM_MENU_FLAG_COUNT]) };
        static PUBLISHED_TREE: Cell<([u8; 256], usize)> = const { Cell::new(([0; 256], 0)) };
        static LARGE_BITMAP: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static REJECT_TREE_WRITE: Cell<bool> = const { Cell::new(false) };
    }
    const INSERTED: u32 = 0x1_0156;
    let mut order = [None; SYSTEM_MENU_MAX_ITEMS];
    for (index, entry) in order[..5].iter_mut().enumerate() {
        *entry = Some(SystemMenuEntry { id: index as u32, item: SystemMenuItem::EMPTY });
    }
    ORDER.set(order);
    let session = SystemMenuSession {
        with_workspace: |operation| {
            operation(&mut vec![0; 64 * 1024]);
            Ok(())
        },
        read_order: |child| {
            assert!(!child);
            let mut snapshot = ORDER.get();
            let flags = FLAGS.get();
            for entry in snapshot.iter_mut().flatten() {
                if let Some(flags) = flags.get(entry.id as usize) {
                    entry.item.flags = *flags;
                }
            }
            Ok(snapshot)
        },
        read_tree: |id, bytes| {
            let packet = match id {
                9 => &b"\x01\x01\0\x56\x01\x01\0\x03One"[..],
                13 | 14 | 17 | 18 | 20 | 21 | 22 => {
                    let (packet, len) = PUBLISHED_TREE.get();
                    bytes[..len].copy_from_slice(&packet[..len]);
                    return Ok(Some(len));
                }
                25 => return LARGE_BITMAP.with_borrow(|packet| {
                    bytes[..packet.len()].copy_from_slice(packet);
                    Ok(Some(packet.len()))
                }),
                10 => &b"\x01\x01\0\x57\x01\x01\0\x03Two"[..],
                15 | 16 => {
                    let mut packet = [0; 34];
                    let field = if id == 15 { 0x1_0156_u32 } else { 30 };
                    packet[..4].copy_from_slice(&field.to_le_bytes());
                    packet[4..8].copy_from_slice(b"D32B");
                    packet[12] = 2;
                    packet[16] = 1;
                    packet[20] = 2;
                    packet[24] = 1;
                    packet[28] = 1;
                    packet[32] = 0x80;
                    bytes[..packet.len()].copy_from_slice(&packet);
                    if id == 16 {
                        bytes[34..45].copy_from_slice(b"\x01\x01\0\x56\x01\x01\0\x03One");
                        return Ok(Some(45));
                    }
                    return Ok(Some(34));
                }

                _ => return Ok(None),
            };
            bytes[..packet.len()].copy_from_slice(packet);
            Ok(Some(packet.len()))
        },
        write_payload: |child, edit, kind, flags, label, packet| {
            assert!(!child);
            if kind == SystemMenuPayload::BitmapCommand && packet.len() > 4096 {
                let SystemMenuTreeEdit::Replace(previous) = edit else { panic!("expected replacement") };
                assert_eq!(previous.item.bitmap, Some(SystemMenuBitmap::Popup(22)));
                assert_eq!(&packet[..4], &INSERTED.to_le_bytes());
                assert_eq!(packet.last(), Some(&0x7e));
                LARGE_BITMAP.with_borrow_mut(|saved| *saved = packet.to_vec());
                let mut item = SystemMenuItem::new(flags, Some(label))?;
                item.bitmap = Some(SystemMenuBitmap::Command(25));
                let mut order = ORDER.get();
                order[0] = Some(SystemMenuEntry { id: previous.id, item });
                ORDER.set(order);
                return Ok((previous.id, 25));
            }
            if kind != SystemMenuPayload::Tree {
                let SystemMenuTreeEdit::Replace(previous) = edit else { panic!("expected replacement") };
                assert_eq!(previous.id, 19);
                assert!(label.is_empty());
                let (asset, bitmap_end) = match kind {
                    SystemMenuPayload::BitmapCommand => {
                        assert_eq!(&packet[..4], &INSERTED.to_le_bytes());
                        (SystemMenuBitmap::Command(17), packet.len())
                    }
                    SystemMenuPayload::BitmapPopup => {
                        let len = u32::from_le_bytes(packet[..4].try_into().unwrap()) as usize;
                        let tree = &packet[4 + len..];
                        let asset = match previous.item.bitmap {
                            Some(SystemMenuBitmap::Popup(18)) => {
                                assert_eq!(tree, b"\x02\x01\0\x56\x01\x01\0\x03One\x01\0\x57\x01\x01\0\x03Two");
                                SystemMenuBitmap::Popup(20)
                            }
                            Some(SystemMenuBitmap::Popup(id @ 20..=21)) => {
                                assert_eq!(tree[0], 3);
                                assert_eq!(&tree[21..28], &[5, if id == 21 { 8 } else { 0 }, 0x58, 1, 1, 0, 0]);
                                assert_eq!(&tree[28..30], &[30, 0]);
                                assert_eq!(&tree[30..34], b"D32B");
                                assert_eq!(&tree[58..60], &[0x80, 0]);
                                SystemMenuBitmap::Popup(id + 1)
                            }
                            _ => {
                                assert_eq!(tree, b"\x01\x01\0\x56\x01\x01\0\x03One");
                                SystemMenuBitmap::Popup(18)
                            }
                        };
                        if matches!(asset, SystemMenuBitmap::Popup(20..=22)) {
                            let (before, _) = PUBLISHED_TREE.get();
                            assert_eq!(&packet[..4 + len], &before[..4 + len]);
                        }
                        (asset, 4 + len)
                    }
                    SystemMenuPayload::Tree => unreachable!(),
                };
                assert_eq!(&packet[4..8], b"D32B");
                assert_eq!(&packet[bitmap_end - 2..bitmap_end], &[0x40, 0]);
                let mut saved = [0; 256];
                saved[..packet.len()].copy_from_slice(packet);
                PUBLISHED_TREE.set((saved, packet.len()));
                let mut item = SystemMenuItem::new(flags, Some(label))?;
                item.bitmap = Some(asset);
                let mut order = ORDER.get();
                order[0] = Some(SystemMenuEntry { id: 19, item });
                ORDER.set(order);
                return Ok((19, match asset {
                    SystemMenuBitmap::Command(id) | SystemMenuBitmap::Popup(id) => id,
                }));
            }
            if REJECT_TREE_WRITE.replace(false) {
                return Err(Error::WindowSession(11));
            }
            let mut item = SystemMenuItem::new(flags, Some(label))?;
            let mut order = ORDER.get();
            let (id, tree) = match edit {
                SystemMenuTreeEdit::Insert(Some(1)) => {
                    assert_eq!(packet, b"\x01\x01\0\x56\x01\x01\0\x03One");
                    order.copy_within(1..5, 2);
                    (8, 9)
                }
                SystemMenuTreeEdit::Replace(previous) if previous.id == 1 => {
                    assert_eq!(packet, b"\x01\x01\0\x56\x01\x01\0\x03One");
                    (1, 12)
                }
                SystemMenuTreeEdit::Replace(previous) => {
                    assert_eq!(previous.id, 8);
                    let mut saved = [0; 256];
                    saved[..packet.len()].copy_from_slice(packet);
                    PUBLISHED_TREE.set((saved, packet.len()));
                    let tree = match previous.item.tree_id {
                        Some(9) => 13,
                        Some(13) => 14,
                        _ => panic!("unexpected tree revision"),
                    };
                    (8, tree)
                }
                _ => panic!("unexpected tree edit"),
            };
            item.tree_id = Some(tree);
            order[1] = Some(SystemMenuEntry { id, item });
            ORDER.set(order);
            Ok((id, tree))
        },
        edit_order: |child, edit| {
            assert!(!child);
            let mut order = ORDER.get();
            match edit {
                SystemMenuEdit::Insert(Some(1), kind, flags, label) => {
                    let mut item = SystemMenuItem::new(flags, Some(label))?;
                    item.command = Some(kind);
                    order.copy_within(1..5, 2);
                    order[1] = Some(SystemMenuEntry { id: 8, item });
                }
                SystemMenuEdit::Replace(previous, command, flags, label) => {
                    assert_eq!(previous.id, 1);
                    assert_eq!(previous.item.tree_id, Some(12));
                    let mut item = SystemMenuItem::new(flags, Some(label))?;
                    item.command = Some(command);
                    order[1] = Some(SystemMenuEntry { id: 1, item });
                }
                SystemMenuEdit::Remove(8) => {
                    order.copy_within(2..6, 1);
                    order[5] = None;
                }
                _ => panic!("unexpected system-menu edit"),
            }
            ORDER.set(order);
            Ok(true)
        },
        read_flags: || Ok(FLAGS.get()),
        replace_flags: |index, previous, next| {
            let mut flags = FLAGS.get();
            if flags[index] != previous {
                return Ok(false);
            }
            flags[index] = next;
            FLAGS.set(flags);
            Ok(true)
        },
        read_items: || unreachable!(),
        replace_item: |_, _, _, _| unreachable!(),
        remove_item: |_| unreachable!(),
        replace_command: |_, _, _, _, _, _| unreachable!(),
    };
    let mut user = User::new(220, 180).with_system_menu_session(session);
    let owner = make_window(&mut user, |user, message| {
        if message.id == WM_INITMENUPOPUP {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
        }
        user.def_window_proc(message)
    });
    user.set_system_menu_enabled(owner, true).unwrap();
    user.send_message(owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let shared = MenuHandle::from_raw(user.window_data(owner).unwrap());
    let capture = user.get_capture().unwrap();
    let bounds = user.get_window_rect(capture).unwrap();
    user.change_menu(shared, MenuChange::Insert(
        MenuSelector::Command(SC_MOVE),
        make_item(MenuItemKind::Command(INSERTED), b"Inserted"),
    )).unwrap();
    assert_eq!(user.get_capture(), Some(capture));
    assert_eq!(user.get_window_rect(capture), Ok(bounds));
    assert!(user.end_menu());
    user.send_message(owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let reopened = user.get_window_rect(user.get_capture().unwrap()).unwrap();
    assert!(reopened.bottom - reopened.top > bounds.bottom - bounds.top);
    assert_eq!(user.menu_item(shared, MenuSelector::Position(1)).unwrap().kind, MenuItemKind::Command(INSERTED));
    let mut label = [0; 9];
    assert_eq!(user.get_menu_string(shared, MenuSelector::Command(INSERTED), &mut label), Ok(8));
    assert_eq!(&label, b"Inserted\0");
    assert!(user.end_menu());

    let private = user.get_system_menu(owner, false).unwrap().unwrap();
    assert_eq!(user.menu_item(private, MenuSelector::Position(1)).unwrap().kind, MenuItemKind::Command(SC_MOVE));
    user.change_menu(shared, MenuChange::Delete(MenuSelector::Command(INSERTED))).unwrap();
    assert_eq!(user.menu_item(shared, MenuSelector::Position(1)).unwrap().kind, MenuItemKind::Command(SC_MOVE));

    let publish = |tree_id| {
        let mut order = ORDER.get();
        let mut item = SystemMenuItem::new(0, Some(b"More")).unwrap();
        item.tree_id = Some(tree_id);
        order.copy_within(1..5, 2);
        order[1] = Some(SystemMenuEntry { id: 8, item });
        ORDER.set(order);
    };
    publish(9);
    let selector = MenuSelector::Position(1);
    assert_eq!(user.get_menu_string(shared, selector, &mut label), Ok(4));
    let first = user.get_sub_menu(shared, 1).unwrap().unwrap();
    assert_eq!(user.menu_item(first, MenuSelector::Position(0)).unwrap().kind, MenuItemKind::Command(INSERTED));
    assert_eq!(user.get_menu_string(shared, selector, &mut label), Ok(4));
    assert_eq!(user.get_sub_menu(shared, 1), Ok(Some(first)));

    let mut order = ORDER.get();
    order[1].as_mut().unwrap().item.tree_id = Some(10);
    ORDER.set(order);
    assert_eq!(user.get_menu_string(shared, selector, &mut label), Ok(4));
    let second = user.get_sub_menu(shared, 1).unwrap().unwrap();
    assert_ne!(first, second);
    assert_eq!(user.menu_item(first, selector), Err(Error::InvalidMenu));
    assert_eq!(user.menu_item(second, MenuSelector::Command(0x1_0157)).unwrap().label, b"Two");
    assert_eq!(user.menu_item(shared, MenuSelector::Position(2)).unwrap().kind, MenuItemKind::Command(SC_MOVE));
    user.change_menu(shared, MenuChange::Delete(selector)).unwrap();
    assert_eq!(user.menu_item(second, selector), Err(Error::InvalidMenu));

    let source = user.create_menu().unwrap();
    user.change_menu(source, MenuChange::Append(make_item(MenuItemKind::Command(INSERTED), b"One"))).unwrap();
    let popup = make_item(MenuItemKind::Popup(source), b"More");
    assert_eq!(user.change_menu(shared, MenuChange::Insert(selector, popup)), Ok(()));
    assert_eq!(user.get_sub_menu(shared, 1), Ok(Some(source)));
    assert_eq!(user.get_menu_string(shared, selector, &mut label), Ok(4));
    assert_eq!(user.get_sub_menu(shared, 1), Ok(Some(source)));
    assert_eq!(user.change_menu(shared, MenuChange::Insert(selector, popup)), Err(Error::InvalidParameter));
    let mut receiver = User::new(220, 180).with_system_menu_session(session);
    let receiver_owner = make_window(&mut receiver, |user, message| {
        if message.id == WM_INITMENUPOPUP {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
        }
        user.def_window_proc(message)
    });
    receiver.set_system_menu_enabled(receiver_owner, true).unwrap();
    receiver.send_message(receiver_owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let peer_parent = receiver.get_capture().unwrap();
    key(&mut receiver, 0x28);
    key(&mut receiver, 0x28);
    key(&mut receiver, 0x27);
    let peer_child = receiver.get_capture().unwrap();
    assert_ne!(peer_child, peer_parent);

    let later = MenuSelector::Command(0x1_0158);
    user.change_menu(source, MenuChange::Append(make_item(MenuItemKind::Command(0x1_0158), b"Later"))).unwrap();
    assert_eq!(user.check_menu_item(source, later, true), Ok(false));
    assert_eq!(ORDER.get()[1].unwrap().item.tree_id, Some(14));
    REJECT_TREE_WRITE.set(true);
    assert_eq!(user.change_menu(source, MenuChange::Delete(later)), Err(Error::WindowSession(11)));
    assert!(user.menu_item(source, later).unwrap().checked);
    assert_eq!(user.get_menu_string(shared, selector, &mut label), Ok(4));
    assert_eq!(user.get_sub_menu(shared, 1), Ok(Some(source)));

    key(&mut receiver, 0x0d);
    assert_eq!(receiver.get_capture(), None);
    assert!(!receiver.is_window(peer_parent));
    assert!(!receiver.is_window(peer_child));
    receiver.send_message(receiver_owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let received_menu = MenuHandle::from_raw(receiver.window_data(receiver_owner).unwrap());
    let received_tree = receiver.get_sub_menu(received_menu, 1).unwrap().unwrap();
    assert_eq!(receiver.menu_item(received_tree, later).unwrap().label, b"Later");
    assert!(receiver.menu_item(received_tree, later).unwrap().checked);

    user.change_menu(shared, MenuChange::Delete(selector)).unwrap();
    assert_eq!(user.menu_item(source, selector), Err(Error::InvalidMenu));

    let source = user.create_menu().unwrap();
    user.change_menu(source, MenuChange::Append(make_item(MenuItemKind::Command(INSERTED), b"One"))).unwrap();
    let popup = make_item(MenuItemKind::Popup(source), b"Replacement");
    user.change_menu(shared, MenuChange::Replace(MenuSelector::Command(SC_MOVE), popup)).unwrap();
    assert_eq!(user.get_sub_menu(shared, 1), Ok(Some(source)));
    assert_eq!(ORDER.get()[1].unwrap().item.tree_id, Some(12));
    let command = make_item(MenuItemKind::Command(SC_MOVE), b"Move");
    user.change_menu(shared, MenuChange::Replace(selector, command)).unwrap();
    assert_eq!(user.menu_item(source, selector), Err(Error::InvalidMenu));
    assert_eq!(user.menu_item(shared, selector).unwrap().kind, MenuItemKind::Command(SC_MOVE));

    let mut order = ORDER.get();
    let mut item = SystemMenuItem::new(0, Some(b"")).unwrap();
    item.bitmap = Some(SystemMenuBitmap::Command(15));
    order.copy_within(0..5, 1);
    order[0] = Some(SystemMenuEntry { id: 19, item });
    ORDER.set(order);
    receiver.end_menu();
    receiver.send_message(receiver_owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let received_menu = MenuHandle::from_raw(receiver.window_data(receiver_owner).unwrap());
    assert!(matches!(receiver.menu_item(received_menu, MenuSelector::Position(0)).unwrap().kind,
        MenuItemKind::SharedBitmapCommand(INSERTED, _)));
    label.fill(0xaa);
    assert_eq!(receiver.get_menu_string(received_menu, MenuSelector::Command(INSERTED), &mut label), Ok(0));
    assert_eq!(label, [0xaa; 9]);
    let mut pixels = [0; 220 * 180];
    let mut gdi = Gdi::new();
    let display = gdi.create_bitmap(220, 180, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, display).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let current = receiver.get_capture().unwrap();
    let rect = receiver.get_window_rect(current).unwrap();
    receiver.paint(current, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(rect.left + 16, rect.top)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(rect.left + 17, rect.top)), Ok(ColorRef::BLACK));

    order[0].as_mut().unwrap().item.bitmap = Some(SystemMenuBitmap::Popup(16));
    ORDER.set(order);
    assert_eq!(receiver.get_menu_string(received_menu, MenuSelector::Position(0), &mut label), Ok(0));
    let submenu = receiver.get_sub_menu(received_menu, 0).unwrap().unwrap();
    assert_eq!(receiver.menu_item(submenu, MenuSelector::Command(INSERTED)).unwrap().label, b"One");

    let mut bits = [0x40, 0];
    let bitmap = gdi.create_packed_bitmap(2, 1, 1, 1, &mut bits).unwrap();
    let item = make_item(MenuItemKind::BitmapCommand(INSERTED, MenuBitmap::new(&gdi, bitmap).unwrap()), b"");
    let row = MenuSelector::Position(0);
    receiver.change_menu_with_graphics(received_menu, MenuChange::Replace(row, item), MenuBreak::None, &gdi).unwrap();
    assert_eq!(ORDER.get()[0].unwrap().item.bitmap, Some(SystemMenuBitmap::Command(17)));
    assert_eq!(receiver.menu_item(submenu, row), Err(Error::InvalidMenu));
    assert_eq!(gdi.bitmap_dimensions(bitmap), Ok((2, 1)));
    assert_eq!(receiver.get_menu_string(received_menu, row, &mut label), Ok(0));
    let MenuItemKind::BitmapCommand(_, retained) = receiver.menu_item(received_menu, row).unwrap().kind
    else { panic!("sender lost its original bitmap") };
    assert_eq!(retained.handle(), bitmap);

    let publisher_submenu = receiver.create_menu().unwrap();
    receiver.change_menu(publisher_submenu, MenuChange::Append(make_item(MenuItemKind::Command(INSERTED), b"One"))).unwrap();
    let item = make_item(MenuItemKind::BitmapPopup(publisher_submenu, retained), b"");
    receiver.change_menu_with_graphics(received_menu, MenuChange::Replace(row, item), MenuBreak::None, &gdi).unwrap();
    assert_eq!(ORDER.get()[0].unwrap().item.bitmap, Some(SystemMenuBitmap::Popup(18)));
    assert_eq!(receiver.get_sub_menu(received_menu, 0), Ok(Some(publisher_submenu)));
    gdi.delete_object(dcpu32_gdi::Object::Bitmap(bitmap)).unwrap();
    let two = make_item(MenuItemKind::Command(0x1_0157), b"Two");
    receiver.change_menu(publisher_submenu, MenuChange::Append(two)).unwrap();
    assert_eq!(ORDER.get()[0].unwrap().item.bitmap, Some(SystemMenuBitmap::Popup(20)));
    assert_eq!(receiver.get_menu_string(received_menu, row, &mut label), Ok(0));
    assert_eq!(receiver.get_sub_menu(received_menu, 0), Ok(Some(publisher_submenu)));
    assert_eq!(receiver.menu_item(publisher_submenu, MenuSelector::Position(1)), Ok(two));
    assert_eq!(user.get_menu_string(shared, row, &mut label), Ok(0));
    let remote_submenu = user.get_sub_menu(shared, 0).unwrap().unwrap();
    assert_eq!(user.menu_item(remote_submenu, MenuSelector::Position(1)), Ok(two));

    let mut nested_bits = [0x80, 0];
    let nested_bitmap = gdi.create_packed_bitmap(2, 1, 1, 1, &mut nested_bits).unwrap();
    let nested_image = make_item(
        MenuItemKind::BitmapCommand(0x1_0158, MenuBitmap::new(&gdi, nested_bitmap).unwrap()), b"",
    );
    receiver.change_menu_with_graphics(
        publisher_submenu, MenuChange::Append(nested_image), MenuBreak::None, &gdi,
    ).unwrap();
    assert_eq!(ORDER.get()[0].unwrap().item.bitmap, Some(SystemMenuBitmap::Popup(21)));
    gdi.delete_object(dcpu32_gdi::Object::Bitmap(nested_bitmap)).unwrap();
    assert_eq!(user.get_menu_string(shared, row, &mut label), Ok(0));
    let remote_submenu = user.get_sub_menu(shared, 0).unwrap().unwrap();
    let nested_command = MenuSelector::Command(0x1_0158);
    assert!(matches!(user.menu_item(remote_submenu, nested_command).unwrap().kind,
        MenuItemKind::SharedBitmapCommand(0x1_0158, _)));
    assert_eq!(user.check_menu_item(remote_submenu, nested_command, true), Ok(false));
    assert_eq!(ORDER.get()[0].unwrap().item.bitmap, Some(SystemMenuBitmap::Popup(22)));
    assert_eq!(user.get_menu_string(shared, row, &mut label), Ok(0));
    assert_eq!(user.get_sub_menu(shared, 0), Ok(Some(remote_submenu)));
    assert!(user.menu_item(remote_submenu, nested_command).unwrap().checked);
    assert_eq!(user.get_system_menu(owner, true), Ok(None));
    user.send_message(owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let top_window = user.get_capture().unwrap();
    key(&mut user, 0x28);
    key(&mut user, 0x27);
    let nested_window = user.get_capture().unwrap();
    assert_ne!(top_window, nested_window);
    let bounds = user.get_window_rect(nested_window).unwrap();
    user.paint(nested_window, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(bounds.left + 16, bounds.bottom - 1)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(bounds.left + 17, bounds.bottom - 1)), Ok(ColorRef::BLACK));

    let mut large_bits = [0; 16 * 260];
    large_bits[0] = 0x80;
    *large_bits.last_mut().unwrap() = 0x7e;
    let bitmap = gdi.create_packed_bitmap(128, 260, 1, 1, &mut large_bits).unwrap();
    let item = make_item(
        MenuItemKind::BitmapCommand(INSERTED, MenuBitmap::new(&gdi, bitmap).unwrap()), b"",
    );
    receiver.change_menu_with_graphics(
        received_menu, MenuChange::Replace(row, item), MenuBreak::None, &gdi,
    ).unwrap();
    gdi.delete_object(dcpu32_gdi::Object::Bitmap(bitmap)).unwrap();

    user.end_menu();
    user.send_message(owner, WM_SYSCOMMAND, SC_MOUSEMENU, 0).unwrap();
    let popup = MenuHandle::from_raw(user.window_data(owner).unwrap());
    let item = user.menu_item(popup, row).unwrap();
    assert!(matches!(item.kind, MenuItemKind::SharedBitmapCommand(INSERTED, _)));
    assert_eq!(item.content_extent(&gdi, dc), Ok(Point::new(128, 260)));
    let window = user.get_capture().unwrap();
    let bounds = user.get_window_rect(window).unwrap();
    user.paint(window, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(bounds.left + 16, bounds.top)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(bounds.left + 17, bounds.top)), Ok(ColorRef::BLACK));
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
                assert_ne!(message.wparam, menu.raw());
                user.set_window_data(window, 2).unwrap();
            }
            WM_INITMENUPOPUP => {
                assert_eq!(user.window_data(window), Ok(2));
                assert_eq!(message.lparam, 1 << 16);
                assert_eq!(message.wparam, user.get_system_menu(window, false).unwrap().unwrap().raw());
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

#[test]
fn menu_label_delimiters_use_byte_offsets_and_separate_the_drawn_runs() {
    for (bytes, value, offset) in [
        (&b"A\tB\0C"[..], 9, 1),
        (b"A\tB\0C", 67, 3),
        (b"A\x80", 0x80, 1),
        (b"A\x80", 0x180, 2),
        (b"", 8, 0),
    ] {
        assert_eq!(menu_character_index(bytes, value), offset);
    }
    let mut user = User::new(80, 60);
    let owner = make_window(&mut user, User::def_window_proc);
    let menu = user.create_menu().unwrap();
    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(10), b"A"))).unwrap();
    user.change_menu(menu, MenuChange::Append(make_item(MenuItemKind::Command(11), b"B"))).unwrap();
    user.set_menu(owner, Some(menu)).unwrap();
    let second_x = (0..40).find(|&x| user.menu_bar_item_at(owner, Point::new(x, 3)) == Ok(Some(1))).unwrap();
    let bounds = user.menu_bar_bounds(owner).unwrap();
    for label in [&b"A\tCtrl+A"[..], b"A\tA"] {
        user.change_menu(menu, MenuChange::Replace(MenuSelector::Position(0), make_item(MenuItemKind::Command(10), label))).unwrap();
        assert_eq!(user.menu_bar_item_at(owner, Point::new(second_x, 3)), Ok(Some(1)));
        assert_eq!(user.menu_bar_bounds(owner), Ok(bounds));
    }
    user.change_menu(menu, MenuChange::Delete(MenuSelector::Command(11))).unwrap();
    let mut pixels = [0; 80 * 60];
    let mut spaced = *include_bytes!("../../gdi/tests/fixtures/probe.fnt");
    spaced[78..80].copy_from_slice(&3u16.to_le_bytes());
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(80, 60, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.set_sys_colors(&[(COLOR_MENU, ColorRef::WHITE), (COLOR_MENUTEXT, ColorRef::BLACK)]).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    let has_ink = |gdi: &Gdi<'_>, left: i32| (0..12).any(|y| (left..left + 8).any(|x| {
        gdi.get_pixel(dc, Point::new(x, y)) == Ok(ColorRef::BLACK)
    }));
    assert!(has_ink(&gdi, 5));
    assert!(!has_ink(&gdi, 13));
    assert!(!has_ink(&gdi, 21));
    let selector = MenuSelector::Position(0);
    user.change_menu(menu, MenuChange::Replace(selector, make_item(MenuItemKind::Command(10), b"A\x08A"))).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    assert!(has_ink(&gdi, 5));
    assert!(!has_ink(&gdi, 13));
    assert!(has_ink(&gdi, 21));
    let before: [[ColorRef; 32]; 12] = core::array::from_fn(|y| core::array::from_fn(|x| {
        gdi.get_pixel(dc, Point::new(x as i32, y as i32)).unwrap()
    }));
    assert!(before[0].contains(&ColorRef::BLACK));
    let font = gdi.create_raster_font(RasterFont::parse(&spaced).unwrap()).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.draw_menu_bar(owner, &mut gdi, dc).unwrap();
    for y in 0..3 {
        for x in 0..32 {
            assert_eq!(gdi.get_pixel(dc, Point::new(x, y)), Ok(ColorRef::WHITE));
        }
    }
    for (y, row) in before.iter().enumerate() {
        for (x, color) in row.iter().enumerate() {
            assert_eq!(gdi.get_pixel(dc, Point::new(x as i32, y as i32 + 3)), Ok(*color));
        }
    }
}

#[test]
fn popup_shortcuts_share_the_measured_column_and_bitmap_items_keep_their_dimensions() {
    let mut user = User::new(160, 100);
    let owner = make_window(&mut user, User::def_window_proc);
    let root = user.create_menu().unwrap();
    let popup = user.create_menu().unwrap();
    user.change_menu(root, MenuChange::Append(make_item(MenuItemKind::Popup(popup), b"File"))).unwrap();
    for (command, label) in [(1, &b"AAAA\tA"[..]), (2, &b"A\tAAA"[..])] {
        user.change_menu(popup, MenuChange::Append(make_item(MenuItemKind::Command(command), label))).unwrap();
    }
    user.set_menu(owner, Some(root)).unwrap();
    let mut pixels = [0; 160 * 100];
    let mut bits = [0; 4];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(160, 100, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let image = gdi.create_packed_bitmap(4, 2, 1, 1, &mut bits).unwrap();
    let item = make_item(MenuItemKind::BitmapCommand(3, MenuBitmap::new(&gdi, image).unwrap()), b"");
    assert_eq!(item.content_extent(&gdi, dc), Ok(Point::new(4, 2)));
    let item = user.menu_item(popup, MenuSelector::Position(0)).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    let width = gdi.text_extent(dc, b"AAAA").unwrap().x;
    assert_eq!(item.content_extent(&gdi, dc), Ok(Point::new(width, (metrics.height + metrics.external_leading) as i32)));
    user.set_sys_colors(&[(COLOR_MENU, ColorRef::WHITE), (COLOR_MENUTEXT, ColorRef::BLACK)]).unwrap();
    let anchor = Point::new(7, 5);
    click_in_bar(&mut user, anchor);
    click(&mut user, WM_LBUTTONUP, anchor);
    let tracked = user.get_capture().unwrap();
    let rect = user.get_window_rect(tracked).unwrap();
    assert_eq!(rect.right - rect.left, (4 + 1 + 3) * 8 + 26);
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let shortcut_x = rect.left + 13 + width + gdi.text_extent(dc, b"0").unwrap().x;
    let mut ink = false;
    for y in 0..16 {
        for x in shortcut_x..shortcut_x + gdi.text_extent(dc, b"A").unwrap().x {
            let at = |dy| gdi.get_pixel(dc, Point::new(x, rect.top + y + dy)).unwrap();
            assert_eq!(at(0), at(18));
            ink |= at(0) == ColorRef::BLACK;
        }
    }
    assert!(ink);

    assert!(user.end_menu());
    user.set_window_procedure(owner, |user, message| {
        if message.id == WM_INITMENUPOPUP {
            let menu = user.get_menu(message.window.unwrap()).unwrap().unwrap();
            let popup = user.get_sub_menu(menu, 0).unwrap().unwrap();
            user.change_menu(popup, MenuChange::Append(make_item(MenuItemKind::Command(5), b"AA"))).unwrap();
        }
        if message.id == WM_COMMAND {
            user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    user.set_window_procedure_on_display(owner, Some(User::def_window_proc_on_display)).unwrap();
    let mut activate = Message::window(owner, WM_NCLBUTTONDOWN, HTMENU as u32, 0);
    activate.screen_point = anchor;
    user.dispatch_message_on_display(activate, &mut gdi, dc).unwrap();
    let tracked = user.get_capture().unwrap();
    let rect = user.get_window_rect(tracked).unwrap();
    let row_height = (metrics.height + metrics.external_leading) as i32;
    let suffix_width = gdi.text_extent(dc, b"AAA").unwrap().x;
    let gap = gdi.text_extent(dc, b"0").unwrap().x;
    assert_eq!(rect.right - rect.left, width + suffix_width + gap + 32);
    assert_eq!(rect.bottom - rect.top, 3 * row_height + 1);
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let shortcut_x = rect.left + 16 + width + gap;
    assert!((rect.top..rect.top + row_height).any(|y| {
        (shortcut_x..shortcut_x + suffix_width).any(|x| gdi.get_pixel(dc, Point::new(x, y)) == Ok(ColorRef::BLACK))
    }));
    let mut select = Message::window(tracked, WM_LBUTTONUP, 0, 0);
    select.screen_point = Point::new(rect.left + 1, rect.top + 2 * row_height);
    user.dispatch_message(select).unwrap();
    assert_eq!(user.window_data(owner), Ok(5));
    assert_eq!(user.get_capture(), None);

    user.change_menu_with_break(
        popup,
        MenuChange::Replace(MenuSelector::Position(0), make_item(MenuItemKind::Command(1), b"AAAA\tA")),
        MenuBreak::Divider,
    ).unwrap();
    user.dispatch_message_on_display(activate, &mut gdi, dc).unwrap();
    let tracked = user.get_capture().unwrap();
    let rect = user.get_window_rect(tracked).unwrap();
    assert_eq!(rect.right - rect.left, 17 + width + suffix_width + gap + 32);
    user.paint(tracked, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let divider = Point::new(rect.left + 16, rect.top);
    assert_eq!(gdi.get_pixel(dc, divider), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(divider.x - 1, divider.y)), Ok(ColorRef::WHITE));
}

#[test]
fn highlight_uses_the_last_matching_command_and_its_immediate_owner() {
    let resources = Resources::parse(MODULE).unwrap();
    let accelerators = load_accelerators(&resources, MENU_ID).unwrap().unwrap();
    let mut user = User::new(120, 80);
    let owner = make_window(&mut user, |user, message| {
        let window = message.window.unwrap();
        match message.id {
            WM_INITMENU | WM_INITMENUPOPUP => panic!("a deeply nested command has no bar position"),
            WM_COMMAND => user.set_window_data(window, message.wparam).unwrap(),
            _ => return user.def_window_proc(message),
        };
        0
    });
    let root = user.create_menu().unwrap();
    let child = user.create_menu().unwrap();
    let nested = user.create_menu().unwrap();
    let command = make_item(MenuItemKind::Command(1), b"Command");
    for (menu, item) in [(root, command), (root, make_item(MenuItemKind::Popup(child), b"File")), (child, command)] {
        user.change_menu(menu, MenuChange::Append(item)).unwrap();
    }
    user.set_menu(owner, Some(root)).unwrap();
    let by_id = MenuSelector::Command(1);
    assert_eq!(user.hilite_menu_item(owner, root, by_id, true), Ok(true));
    assert_eq!(user.menu_item_state(root, 1, MF_BYPOSITION, MF_HILITE), Ok(MF_HILITE));
    user.change_menu(child, MenuChange::Append(make_item(MenuItemKind::Popup(nested), b"More"))).unwrap();
    user.change_menu(nested, MenuChange::Append(command)).unwrap();
    assert_eq!(user.hilite_menu_item(owner, root, by_id, true), Err(Error::InvalidParameter));
    assert_eq!(user.menu_item_state(root, 1, MF_BYPOSITION, MF_HILITE), Ok(0));
    let input = Message::window(owner, WM_CHAR, u32::from(b'c'), 0);
    assert_eq!(user.translate_accelerator(owner, accelerators, &input, KeyModifiers::default()), Ok(true));
    assert_eq!(user.window_data(owner), Ok(1));
}
