use dcpu32_win_user::{
    resources::{ResourceId, Resources},
    *,
};

const FIXTURE: &[u8] = include_bytes!("fixtures/dialog.ne");
const RESOURCE: ResourceId<'static> = ResourceId::Number(9);

fn dispatch_key(user: &mut User, dialog: WindowHandle, key: u32, down: bool, shift: bool) {
    user.post_key_with_modifiers(
        key,
        down,
        KeyModifiers {
            shift,
            control: false,
        },
    )
    .unwrap();
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert!(user.is_dialog_message(dialog, message).unwrap());
}

fn owner(user: &mut User) -> WindowHandle {
    let class = user
        .register_class(
            b"Owner",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(5, 5, 160, 130),
        title: b"Owner",
        visible: true,
    })
    .unwrap()
}

#[test]
fn dialog_payload_validates_all_items_and_ignores_aligned_tail() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let template = load_dialog_template(&resources, RESOURCE).unwrap().unwrap();
    assert_eq!(template.rect, Rect::new(303, 21, 354, 99));
    assert_eq!(template.title, b"Setup");
    let controls: Vec<_> = template.controls().collect();
    assert_eq!(controls.len(), 6);
    assert_eq!(controls[4].class, DialogControlClass::Builtin(0x83));
    assert_eq!(controls[4].title, ResourceId::Number(0));
    assert_eq!(controls[4].style & 0x0020_0000, 0x0020_0000);
    assert_eq!(controls[4].style & 0x0002_0000, 0x0002_0000);
    assert_eq!(controls[5].class, DialogControlClass::Named(b"ScrollBar"));
    assert_eq!(controls[0].class, DialogControlClass::Builtin(0x82));
    assert_eq!(controls[0].id, 0xffff);
    assert_eq!(controls[0].title, ResourceId::Name(b"Name"));
    assert_eq!(controls[1].style, 0x50010080);
    assert_eq!(controls[1].rect, Rect::new(4, 14, 46, 26));
    assert_eq!(
        load_dialog_template(&resources, ResourceId::Number(10)),
        Ok(None)
    );
    let raw = resources
        .find(ResourceId::Number(5), RESOURCE)
        .unwrap()
        .unwrap();
    for end in 0..raw.len() {
        assert!(
            DialogTemplate::parse(&raw[..end]).is_err(),
            "truncated length {end}"
        );
    }
    let mut padded = raw.to_vec();
    padded.extend_from_slice(b"NE padding");
    assert_eq!(
        DialogTemplate::parse(&padded)
            .unwrap()
            .controls()
            .collect::<Vec<_>>(),
        controls
    );
    let mut numbered = raw.to_vec();
    numbered.splice(36..41, [0xff, 0x34, 0x12]);
    assert_eq!(
        DialogTemplate::parse(&numbered)
            .unwrap()
            .controls()
            .next()
            .unwrap()
            .title,
        ResourceId::Number(0x1234)
    );
}

#[test]
fn dialog_item_integers_use_the_entire_32_bit_range_and_report_translation() {
    let mut user = User::new(720, 348);
    let dialog = owner(&mut user);
    let id = 0x1_2345;
    let edit = user
        .create_edit(EditSpec {
            parent: dialog,
            rect: Rect::new(1, 1, 128, 21),
            text: b"",
            visible: true,
            id,
        })
        .unwrap();
    for (value, signed, text) in [
        (0, false, &b"0"[..]),
        (i32::MAX as u32, true, &b"2147483647"[..]),
        (i32::MIN as u32, true, &b"-2147483648"[..]),
        (u32::MAX, true, &b"-1"[..]),
        (u32::MAX, false, &b"4294967295"[..]),
    ] {
        user.set_dlg_item_int(dialog, id, value, signed).unwrap();
        assert_eq!(user.get_window_text(edit), Ok(text));
        assert_eq!(user.get_dlg_item_int(dialog, id, signed), Ok((value, true)));
    }
    for (text, signed, expected) in [
        (&b"  42"[..], false, (42, true)),
        (&b"  -42"[..], true, ((-42_i32) as u32, true)),
        (&b"17kg"[..], false, (17, false)),
        (&b"-17kg"[..], true, ((-17_i32) as u32, false)),
        (&b"42 "[..], true, (42, false)),
        (&b"-42"[..], false, (0, false)),
        (&b"+42"[..], true, (0, false)),
        (&b"   "[..], false, (0, true)),
        (&b" -"[..], true, (0, true)),
        (&b"2147483648"[..], true, (0, false)),
        (&b"-2147483649"[..], true, (0, false)),
        (&b"4294967296"[..], false, (0, false)),
        (&b"9999999999999999999999999"[..], false, (0, false)),
        (
            &b"0000000000000000000000000000000000000023"[..],
            false,
            (23, true),
        ),
        (&[0xa0, b'4'][..], false, (0, false)),
    ] {
        user.set_dlg_item_text(dialog, id, text).unwrap();
        assert_eq!(
            user.get_dlg_item_int(dialog, id, signed),
            Ok(expected),
            "{text:?}"
        );
    }
    assert_eq!(
        user.get_dlg_item_int(dialog, id + 1, true),
        Err(Error::InvalidWindow)
    );
    assert_eq!(
        user.set_dlg_item_int(dialog, id + 1, 0, true),
        Err(Error::InvalidWindow)
    );
}

#[test]
fn child_dialog_is_nested_and_keeps_its_parent_active() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut template = load_dialog_template(&resources, RESOURCE).unwrap().unwrap();
    template.rect = Rect::new(1, 2, 145, 128);
    let mut user = User::new(720, 348);
    let parent = owner(&mut user);
    user.set_active_window(Some(parent)).unwrap();
    let spec = DialogSpec { owner: Some(parent), units: DialogUnits::new(4, 8).unwrap(), procedure: None };

    for (style, expected) in [(DS_ABSALIGN, Rect::new(6, 7, 150, 133)), (0, Rect::new(11, 12, 155, 138))] {
        template.style = WS_CHILD | 0x1000_0000 | style;
        let dialog = user.create_dialog_from_template(&resources, template, spec).unwrap();
        assert!(user.is_child(parent, dialog));
        assert_eq!(user.get_parent(dialog), Ok(Some(parent)));
        assert_eq!(user.get_window_owner(dialog), Ok(None));
        assert_eq!(user.get_window_rect(dialog), Ok(expected));
        assert_eq!(user.get_active_window(), Some(parent));
        assert!(user.is_window_visible(dialog));
        assert!(user.is_child(dialog, user.get_focus().unwrap()));
    }

    assert_eq!(
        user.create_dialog_from_template(&resources, template, DialogSpec { owner: None, ..spec }),
        Err(Error::InvalidWindow)
    );
    template.menu = ResourceId::Number(1);
    assert_eq!(
        user.create_dialog_from_template(&resources, template, spec),
        Err(Error::Unsupported)
    );
    user.destroy_window(parent).unwrap();
    assert_eq!(user.children(WindowHandle::DESKTOP).count(), 0);
}

#[test]
fn child_dialog_box_initializes_and_can_end_while_its_parent_is_disabled() {
    let mut module = FIXTURE.to_vec();
    module[0x93] = 0x50;
    let resources = Resources::parse(&module).unwrap();
    let mut user = User::new(720, 348);
    let parent = owner(&mut user);
    user.set_focus(Some(parent)).unwrap();
    for finish_in_init in [true, false] {
        user.set_window_data(parent, u32::from(finish_in_init)).unwrap();
        let result = user.dialog_box::<Error>(
            &resources, RESOURCE,
            DialogSpec {
                owner: Some(parent), units: DialogUnits::new(4, 8).unwrap(),
                procedure: Some(|user, message| {
                    if matches!(message.id, WM_INITDIALOG | WM_USER) {
                        let dialog = message.window.unwrap();
                        let parent = user.get_parent(dialog).unwrap().unwrap();
                        assert!(user.is_child(parent, dialog));
                        assert!(!user.is_window_enabled(parent));
                        if message.id == WM_USER || user.window_data(parent) == Ok(1) {
                            user.end_dialog(dialog, 0x1234_5678).unwrap();
                            assert!(!user.is_window_visible(dialog));
                            assert!(user.is_window_enabled(parent));
                        } else {
                            user.post_message(Message::window(dialog, WM_USER, 0, 0)).unwrap();
                        }
                        return 1;
                    }
                    0
                }),
            },
            |_| panic!("The dialog ends without waiting for input"),
            |user, message| {
                assert_eq!(message.id, WM_PAINT);
                user.validate_rect(message.window.unwrap(), None)
            },
        );
        assert_eq!(result, Ok(Some(0x1234_5678)));
        assert_eq!(user.get_focus(), Some(parent));
        assert!(user.is_window_enabled(parent));
        assert_eq!(user.children(parent).count(), 0);
    }
}

#[test]
fn child_dialog_box_routes_keyboard_and_mouse_inside_the_modal_branch() {
    let mut module = FIXTURE.to_vec();
    module[0x93] = 0x50;
    module[0x95..0x99].copy_from_slice(&[1, 0, 2, 0]);
    let resources = Resources::parse(&module).unwrap();
    let mut user = User::new(720, 348);
    let parent = owner(&mut user);
    let peer = user.create_button(ButtonSpec {
        parent, rect: Rect::new(90, 5, 120, 25), text: b"Peer", visible: true,
        id: 8, kind: ButtonKind::Push,
    }).unwrap();
    user.set_focus(Some(peer)).unwrap();
    let mut tab_sent = false;
    let mut click_sent = false;
    let result = user.dialog_box::<Error>(
        &resources, RESOURCE,
        DialogSpec {
            owner: Some(parent), units: DialogUnits::new(4, 8).unwrap(),
            procedure: Some(|user, message| {
                if message.id == WM_COMMAND && message.wparam == IDOK {
                    let dialog = message.window.unwrap();
                    assert_eq!(message.source_window, user.get_dlg_item(dialog, IDOK).unwrap());
                    user.end_dialog(dialog, 93).unwrap();
                    return 1;
                }
                i32::from(message.id == WM_INITDIALOG)
            }),
        },
        |user| {
            let dialog = user.children(parent).find(|&window| window != peer).unwrap();
            assert!(!user.is_window_enabled(parent));
            assert_eq!(user.set_focus(Some(peer)), Err(Error::InvalidWindow));
            let peer_bounds = user.get_window_rect(peer)?;
            assert_eq!(user.query_window_from_point_in(parent,
                Point::new(peer_bounds.left + 2, peer_bounds.top + 2)), Some(parent));
            if !tab_sent {
                assert_eq!(user.get_focus(), user.get_dlg_item(dialog, 0x1234).unwrap());
                user.post_key(9, true)?;
                tab_sent = true;
            } else {
                assert!(!click_sent, "The button click must finish the dialog");
                click_sent = true;
                let button = user.get_dlg_item(dialog, IDOK)?.unwrap();
                assert_eq!(user.get_focus(), Some(button));
                let bounds = user.get_window_rect(button)?;
                let point = Point::new(bounds.left + 2, bounds.top + 2);
                user.post_mouse(WM_LBUTTONDOWN, point, MK_LBUTTON)?;
                user.post_mouse(WM_LBUTTONUP, point, 0)?;
            }
            Ok(true)
        },
        |user, message| {
            if message.id == WM_PAINT {
                return user.validate_rect(message.window.unwrap(), None);
            }
            user.dispatch_message(message).map(|_| ())
        },
    );
    assert_eq!(result, Ok(Some(93)));
    assert_eq!(user.get_focus(), Some(peer));
}

#[test]
fn owned_popup_dialog_uses_owner_client_origin_unless_absolutely_aligned() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    user.set_window_long(owner, GWL_STYLE,
        user.get_window_long(owner, GWL_STYLE).unwrap() | WS_CAPTION).unwrap();
    let origin = user.client_to_screen(owner, Point::default()).unwrap();
    assert_ne!(origin, Point::new(5, 5));

    let spec = DialogSpec { owner: Some(owner), units: DialogUnits::new(4, 8).unwrap(), procedure: None };
    let mut template = load_dialog_template(&resources, RESOURCE).unwrap().unwrap();
    let relative = user.create_dialog_from_template(&resources, template, spec).unwrap();
    let mut expected = template.rect;
    rects::offset_rect(&mut expected, origin.x, origin.y).unwrap();
    assert_eq!(user.get_window_rect(relative), Ok(expected));
    user.destroy_window(relative).unwrap();

    template.style |= DS_ABSALIGN;
    let absolute = user.create_dialog_from_template(&resources, template, spec).unwrap();
    assert_eq!(user.get_window_rect(absolute), Ok(template.rect));
}

#[test]
fn create_dialog_offsets_the_outer_frame_at_the_right_and_bottom_edges() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(320, 200);
    let units = DialogUnits::new(4, 8).unwrap();
    let spec = DialogSpec { owner: None, units, procedure: None };
    let mut template = DialogTemplate::parse(&[
        0, 0, 0xc0, 0x90, 0, // A visible popup with a caption and no controls.
        0, 0, 0, 0, 48, 0, 40, 0, 0, 0, 0,
    ]).unwrap();
    for (client, right, bottom) in [
        (Rect::new(280, 60, 328, 100), 312, None),
        (Rect::new(0, 0, 500, 300), 312, Some(192)),
    ] {
        template.rect = client;
        let dialog = user.create_dialog_from_template(&resources, template, spec).unwrap();
        let actual = user.get_window_rect(dialog).unwrap();
        let mut outer = client;
        user.adjust_window_rect(&mut outer, WS_CAPTION, false).unwrap();
        assert_eq!(actual.right, right);
        assert_eq!(actual.bottom, bottom.unwrap_or(outer.bottom));
        assert_eq!(actual.right - actual.left, outer.right - outer.left);
        assert_eq!(actual.bottom - actual.top, outer.bottom - outer.top);
        assert_eq!(user.get_client_rect(dialog), Ok(Rect::new(0, 0,
            client.right - client.left, client.bottom - client.top)));
        user.destroy_window(dialog).unwrap();
    }
}

#[test]
fn named_dialog_class_runs_creation_and_dialog_callbacks_with_the_selected_menu() {
    let module = *include_bytes!("fixtures/string-table.ne");
    let application = Resources::parse(&module).unwrap();
    let mut defaults = module;
    let label = defaults.windows(7).position(|bytes| bytes == b"Actions").unwrap();
    defaults[label..label + 7].copy_from_slice(b"Default");
    let defaults = Resources::parse(&defaults).unwrap();
    let mut user = User::new(220, 100);
    let class = user.register_class(b"AppDialog", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        match message.id {
            WM_NCCREATE | WM_CREATE => {
                let creation = user.window_creation(window).unwrap();
                assert_eq!(creation.style & (WS_CAPTION | WS_SYSMENU), WS_CAPTION | WS_SYSMENU);
                assert_eq!(creation.frame_style, WS_CAPTION);
                assert_eq!(creation.menu, user.get_menu(window).unwrap());
                assert!(creation.menu.is_some());
                let old = if message.id == WM_NCCREATE { 0 } else { 1 };
                assert_eq!(user.set_window_data(window, old + 1), Ok(old));
            }
            WM_INITDIALOG => assert_eq!(user.get_window_long(window, DWL_USER), Ok(2)),
            _ => {}
        }
        user.def_dialog_proc(message)
    }}).unwrap();
    user.set_class_menu_resource(class, Some((&defaults, ResourceId::Number(1)))).unwrap();
    let style = 0x9000_0000u32 | WS_CAPTION | WS_SYSMENU;
    let mut bytes = style.to_le_bytes().to_vec();
    bytes.push(0);
    for word in [2i16, 3, 150, 65] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(b"\0AppDialog\0Title\0");
    let spec = DialogSpec {
        owner: None, units: DialogUnits::new(4, 8).unwrap(), procedure: Some(|user, message| {
            if message.id == WM_INITDIALOG {
                let window = message.window.unwrap();
                assert_eq!(user.get_class_name(window), Ok(&b"AppDialog"[..]));
                assert_eq!(user.set_window_data(window, 3), Ok(2));
                return 1;
            }
            0
        }),
    };
    let first = user.create_dialog_from_template(&application, DialogTemplate::parse(&bytes).unwrap(), spec).unwrap();
    let first_menu = user.get_menu(first).unwrap().unwrap();
    assert_eq!(user.menu_item(first_menu, MenuSelector::Position(0)).unwrap().label, b"Default");
    assert_eq!(user.window_data(first), Ok(3));
    let mut outer = Rect::new(2, 3, 152, 68);
    user.adjust_window_rect(&mut outer, style, true).unwrap();
    assert_eq!(user.get_window_rect(first), Ok(outer));
    assert_eq!(user.get_client_rect(first), Ok(Rect::new(0, 0, 150, 65)));
    assert_eq!(user.client_to_screen(first, Point::default()), Ok(Point::new(2, 3)));
    bytes.splice(13..14, [0xff, 1, 0]);
    let second = user.create_dialog_from_template(&application, DialogTemplate::parse(&bytes).unwrap(), spec).unwrap();
    let second_menu = user.get_menu(second).unwrap().unwrap();
    assert_ne!(first_menu, second_menu);
    assert_eq!(user.menu_item(second_menu, MenuSelector::Position(0)).unwrap().label, b"Actions");
    assert_eq!(user.window_data(second), Ok(3));
    bytes[16] = b'Z';
    assert_eq!(user.create_dialog_from_template(&application, DialogTemplate::parse(&bytes).unwrap(), spec), Err(Error::InvalidClass));
}

#[test]
fn named_dialog_controls_use_registered_text_handlers_and_length_messages() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut template = resources
        .find(ResourceId::Number(5), RESOURCE)
        .unwrap()
        .unwrap()
        .to_vec();
    let edit_class = 0xc8 - 0x90;
    assert_eq!(template[edit_class], 0x81);
    let style_bytes = &mut template[edit_class - 4..edit_class];
    let flags = dcpu32_win_user::WS_DISABLED | dcpu32_win_user::WS_GROUP | dcpu32_win_user::WS_BORDER;
    let style = u32::from_le_bytes(style_bytes.try_into().unwrap()) | flags;
    style_bytes.copy_from_slice(&style.to_le_bytes());
    assert_eq!(&template[edit_class + 1..edit_class + 3], &[0, 0]);
    template.splice(edit_class + 2..edit_class + 3, [3, 0xfe, 0, 0x84]);
    template.splice(edit_class..=edit_class, b"CustomNumber\0".iter().copied());
    let style = u32::from_le_bytes(template[..4].try_into().unwrap()) | WS_DISABLED;
    template[..4].copy_from_slice(&style.to_le_bytes());
    assert_eq!(template[13], 0);
    template.splice(13..14, [0xff, 1, 0]);
    let template = DialogTemplate::parse(&template).unwrap();
    let application = Resources::parse(include_bytes!("fixtures/string-table.ne")).unwrap();

    let mut user = User::new(720, 348);
    let class = user
        .register_class(
            b"CustomNumber",
            Class {
                procedure: |user, message| {
                    let window = message.window.unwrap();
                    if matches!(message.id, WM_NCCREATE | WM_CREATE) {
                        let flags = dcpu32_win_user::WS_DISABLED | dcpu32_win_user::WS_GROUP
                            | dcpu32_win_user::WS_TABSTOP | dcpu32_win_user::WS_BORDER;
                        let creation = user.window_creation(window).unwrap();
                        if let Some(parent) = creation.spec.parent {
                            assert!(!user.is_window_enabled(parent));
                            let menu = user.get_menu(parent).unwrap().unwrap();
                            assert_eq!(user.menu_item(menu, MenuSelector::Position(0)).unwrap().label, b"Actions");
                            assert_eq!(user.menu_bar_bounds(parent).unwrap().bottom,
                                user.client_to_screen(parent, Point::default()).unwrap().y);
                            assert_eq!(creation.style & flags, flags);
                            assert_eq!(creation.control_id, Some(0x1234));
                            assert_eq!(creation.creation_data, &[0xfe, 0, 0x84]);
                            assert!(!user.is_window_enabled(window));
                            assert_eq!(user.get_dlg_item(parent, 0x1234), Ok(Some(window)));
                            if message.id == WM_NCCREATE {
                                let spec = WindowSpec {
                                    class: creation.spec.class, parent: None,
                                    rect: Rect::new(0, 0, 16, 16), title: b"Nested", visible: false,
                                };
                                let nested = user.create_window(spec).unwrap();
                                assert_eq!(user.window_creation(window).unwrap().creation_data, &[0xfe, 0, 0x84]);
                                user.destroy_window(nested).unwrap();
                            }
                        } else {
                            assert!(creation.creation_data.is_empty());
                        }
                    }
                    assert_ne!(message.id, dcpu32_win_user::WM_ENABLE);
                    if message.id == WM_GETTEXTLENGTH && user.window_data(window) == Ok(1) {
                        return 9;
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    user.set_class_text_handlers(
        class,
        WindowTextHandlers {
            read: Some(|user, window| {
                let text = user.default_window_text(window)?;
                Ok(text.strip_prefix(b"#").unwrap_or(text))
            }),
            write: Some(|user, window, text| match text {
                b"deny" => Err(Error::InvalidParameter),
                b"42" => user.set_default_window_text(window, b"#73"),
                _ => user.set_default_window_text(window, text),
            }),
        },
    )
    .unwrap();
    let dialog = user
        .create_dialog_from_template(
            &application,
            template,
            DialogSpec {
                owner: None,
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: None,
            },
        )
        .unwrap();
    let control = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    assert_eq!(user.get_class_name(control), Ok(&b"CustomNumber"[..]));
    assert!(matches!(user.window_creation(control), Err(Error::InvalidParameter)));

    user.set_dlg_item_int(dialog, 0x1234, 42, false).unwrap();
    assert_eq!(user.default_window_text(control), Ok(&b"#73"[..]));
    assert_eq!(user.get_window_text(control), Ok(&b"73"[..]));
    assert_eq!(user.get_dlg_item_int(dialog, 0x1234, false), Ok((73, true)));
    let mut text = [0xff; 2];
    assert_eq!(user.get_dlg_item_text(dialog, 0x1234, &mut text), Ok(1));
    assert_eq!(&text, b"7\0");
    assert_eq!(user.get_window_text_length(control), Ok(2));
    assert_eq!(
        user.set_window_text(control, b"bad\0value"),
        Err(Error::InvalidParameter)
    );
    assert_eq!(
        user.set_dlg_item_text(dialog, 0x1234, b"deny"),
        Err(Error::InvalidParameter)
    );
    assert_eq!(user.get_window_text(control), Ok(&b"73"[..]));

    user.set_window_data(control, 1).unwrap();
    assert_eq!(user.get_window_text_length(control), Ok(9));
    user.set_class_text_handlers(class, WindowTextHandlers::default())
        .unwrap();
    user.set_dlg_item_text(dialog, 0x1234, b"17 kg").unwrap();
    assert_eq!(
        user.get_dlg_item_int(dialog, 0x1234, false),
        Ok((17, false))
    );
    let menu = user.get_menu(dialog).unwrap().unwrap();
    user.destroy_window(dialog).unwrap();
    assert_eq!(user.destroy_menu(menu), Err(Error::InvalidMenu));
}

#[test]
fn dialog_callback_reports_a_separate_result_for_each_message() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let dialog = user.create_dialog(&resources, RESOURCE, DialogSpec {
        owner: None,
        units: DialogUnits::new(8, 14).unwrap(),
        procedure: Some(|user, message| {
            let dialog = message.window.unwrap();
            match message.id {
                WM_INITDIALOG => 1,
                WM_USER => {
                    if message.wparam != 0 {
                        let result = -0x3456_7890_i32 as u32;
                        assert_eq!(user.set_window_long(dialog, DWL_MSGRESULT, result), Ok(0));
                        assert_eq!(user.get_window_word(dialog, DWL_MSGRESULT), Ok(result));
                        assert_eq!(user.set_dialog_message_result(dialog, result as i32), Ok(result as i32));
                    }
                    7
                }
                WM_COMMAND if message.wparam == IDCANCEL => {
                    user.set_dialog_message_result(dialog, 0x2345_6789).unwrap();
                    1
                }
                _ => 0,
            }
        }),
    }).unwrap().unwrap();

    assert_eq!(user.get_focus(), user.get_dlg_item(dialog, 0x1234).unwrap());
    user.set_window_data(dialog, 81).unwrap();
    assert_eq!(user.get_window_long(dialog, DWL_USER), Ok(81));
    assert_eq!(user.set_window_word(dialog, DWL_USER, 82), Ok(81));
    assert_eq!(user.get_window_long(dialog, DWL_DLGPROC), Err(Error::Unsupported));
    assert!(matches!(user.get_window_long_value(dialog, DWL_DLGPROC), Ok(WindowLong::DialogProcedure(Some(_)))));
    assert_eq!(user.set_window_long(dialog, DWL_DLGPROC, 1), Err(Error::Unsupported));
    let saved = user.set_window_long_value(dialog, DWL_DLGPROC, WindowLong::DialogProcedure(None)).unwrap();
    assert!(matches!(saved, WindowLong::DialogProcedure(Some(_))));
    assert!(matches!(user.get_window_long_value(dialog, DWL_DLGPROC), Ok(WindowLong::DialogProcedure(None))));
    assert!(matches!(user.set_window_long_value(dialog, DWL_DLGPROC, saved), Ok(WindowLong::DialogProcedure(None))));
    assert_eq!(user.set_window_word(dialog, DWL_MSGRESULT, 0x8765_4321), Ok(0));
    assert_eq!(user.get_window_long(dialog, DWL_MSGRESULT), Ok(0x8765_4321));
    assert_eq!(user.send_message(dialog, WM_USER, 1, 0), Ok(-0x3456_7890));
    assert_eq!(user.send_message(dialog, WM_USER, 0, 0), Ok(0));
    assert_eq!(user.send_message(dialog, WM_CLOSE, 0, 0), Ok(0x2345_6789));
    assert_eq!(user.window_data(dialog), Ok(82));
    assert!(user.is_window(dialog));
}

#[test]
fn closing_a_modeless_dialog_lets_its_procedure_handle_cancel() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let dialog = user.create_dialog(&resources, RESOURCE, DialogSpec {
        owner: None, units: DialogUnits::new(8, 14).unwrap(), procedure: Some(|user, message| {
            let dialog = message.window.unwrap();
            match message.id {
                WM_CLOSE if user.window_data(dialog) == Ok(2) => return 1,
                WM_CLOSE if user.window_data(dialog) == Ok(4) => {
                    let old = user.set_dialog_procedure(dialog, Some(|user, message| {
                        assert_eq!((message.id, message.wparam), (WM_COMMAND, IDCANCEL));
                        let dialog = message.window.unwrap();
                        assert_eq!(user.set_window_long(dialog, DWL_USER, 5), Ok(4));
                        user.set_dialog_message_result(dialog, 17).unwrap();
                        1
                    })).unwrap();
                    assert!(old.is_some());
                }
                WM_COMMAND => {
                    assert_eq!((message.wparam, message.lparam, message.source_window), (IDCANCEL, 0, None));
                    if user.window_data(dialog) == Ok(3) {
                        user.destroy_window(dialog).unwrap();
                        return 1;
                    }
                    assert_eq!(user.set_window_data(dialog, 1), Ok(0));
                }
                _ => {}
            }
            0
        }),
    }).unwrap().unwrap();
    user.send_message(dialog, WM_CLOSE, 0, 0).unwrap();
    assert!(user.is_window(dialog));
    assert_eq!(user.window_data(dialog), Ok(1));
    user.set_window_data(dialog, 2).unwrap();
    assert_eq!(user.send_message(dialog, WM_CLOSE, 0, 0), Ok(0));
    assert_eq!(user.window_data(dialog), Ok(2));
    let original = user.get_dialog_procedure(dialog).unwrap();
    user.set_window_data(dialog, 4).unwrap();
    assert_eq!(user.send_message(dialog, WM_CLOSE, 0, 0), Ok(17));
    assert_eq!(user.window_data(dialog), Ok(5));
    assert!(user.set_dialog_procedure(dialog, original).unwrap().is_some());
    user.set_window_data(dialog, 3).unwrap();
    user.send_message(dialog, WM_CLOSE, 0, 0).unwrap();
    assert!(!user.is_window(dialog));
}

#[test]
fn dialog_activation_restores_the_saved_control_and_skips_stale_handles() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    let dialog = user.create_dialog(&resources, RESOURCE, DialogSpec {
        owner: Some(owner), units: DialogUnits::new(8, 14).unwrap(), procedure: None,
    }).unwrap().unwrap();
    let edit = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    let okay = user.get_dlg_item(dialog, IDOK).unwrap().unwrap();

    user.set_focus(Some(edit)).unwrap();
    user.set_focus(Some(owner)).unwrap();
    user.set_active_window(Some(dialog)).unwrap();
    assert_eq!(user.get_focus(), Some(edit));

    user.show_window(dialog, false).unwrap();
    user.set_focus(Some(owner)).unwrap();
    user.show_window(dialog, true).unwrap();
    user.set_active_window(Some(dialog)).unwrap();
    assert_eq!(user.get_focus(), Some(edit));

    user.set_focus(Some(owner)).unwrap();
    user.set_focus(Some(okay)).unwrap();
    assert_eq!(user.get_focus(), Some(okay));
    user.set_focus(Some(owner)).unwrap();
    user.destroy_window(okay).unwrap();
    user.set_active_window(Some(dialog)).unwrap();
    assert_eq!(user.get_focus(), Some(owner));
}

#[test]
fn modeless_dialog_initializes_controls_and_routes_tab_and_button_input() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static NON_CLIENT_DESTROYED: AtomicBool = AtomicBool::new(false);
    static INITIAL_FOCUS: AtomicBool = AtomicBool::new(false);

    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    let dialog = user
        .create_dialog(
            &resources,
            RESOURCE,
            DialogSpec {
                owner: Some(owner),
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: Some(|user, message| {
                    let window = message.window.unwrap();
                    match message.id {
                        WM_NCCREATE | WM_CREATE => {
                            panic!("The dialog callback is installed after window construction")
                        }
                        WM_INITDIALOG => {
                            let edit = user.get_dlg_item(window, 0x1234).unwrap().unwrap();
                            assert_eq!(message.wparam, edit.raw());
                            assert!(!user.is_window_visible(window));
                            assert!(!user.is_window_visible(edit));
                            user.set_window_procedure(edit, |user, message| {
                                let edit = message.window.unwrap();
                                let original = user.get_class_procedure(edit).unwrap();
                                if message.id == WM_SETFOCUS {
                                    assert!(!user.is_window_visible(edit));
                                    INITIAL_FOCUS.store(true, Ordering::Relaxed);
                                    user.set_window_procedure(edit, original).unwrap();
                                }
                                user.call_window_proc(original, message)
                            }).unwrap();
                            assert_eq!(user.children(window).count(), 6);
                            let list = user.get_dlg_item(window, 6).unwrap().unwrap();
                            assert_eq!(user.get_class_name(list), Ok(&b"LISTBOX"[..]));
                            let scrollbar = user.get_dlg_item(window, 7).unwrap().unwrap();
                            assert_eq!(user.get_class_name(scrollbar), Ok(&b"SCROLLBAR"[..]));
                            user.set_dlg_item_text(window, 0x1234, b"Seed").unwrap();
                            1
                        }
                        WM_SETVISIBLE => {
                            assert_eq!((message.wparam, message.lparam), (1, 0));
                            assert!(INITIAL_FOCUS.load(Ordering::Relaxed));
                            assert!(user.is_window_visible(window));
                            assert_eq!(user.get_focus(), user.get_dlg_item(window, 0x1234).unwrap());
                            user.set_window_data(window, 1).unwrap();
                            0
                        }
                        WM_COMMAND if message.wparam == 1 => {
                            assert_eq!(
                                message.source_window,
                                user.get_dlg_item(window, 1).unwrap()
                            );
                            user.set_window_data(window, 99).unwrap();
                            1
                        }
                        WM_NCDESTROY => {
                            assert_eq!(user.children(window).count(), 6);
                            assert!(user.get_dlg_item(window, 0x1234).unwrap().is_some());
                            NON_CLIENT_DESTROYED.store(true, Ordering::Relaxed);
                            0
                        }
                        _ => 0,
                    }
                }),
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(user.get_class_name(dialog), Ok(&b"#32770"[..]));
    assert_eq!(user.find_class(b"dIaLoG"), Some(ClassHandle::DIALOG));
    assert_eq!(user.find_class(b"#032770"), Some(ClassHandle::DIALOG));
    assert_eq!(user.find_window_by_class(Some(ClassSelector::IntegerAtom(0x8002)), Some(b"Setup")), Some(dialog));
    assert_eq!(user.get_class_word(dialog, GCW_STYLE), Ok(CS_DBLCLKS));
    let mut name = [0; 4];
    assert_eq!(user.get_class_name_into(dialog, &mut name), Ok(3));
    assert_eq!(&name, b"#70\0");
    assert_eq!(user.get_parent(dialog), Ok(Some(owner)));
    assert!(!user.is_child(owner, dialog));
    assert_eq!(
        user.get_window_rect(dialog),
        Ok(Rect::new(610, 42, 712, 179))
    );
    assert_eq!(
        user.map_dialog_rect(dialog, Rect::new(1, 1, 3, 5)),
        Ok(Rect::new(2, 2, 6, 9))
    );
    let edit = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    let push = user.get_dlg_item(dialog, 1).unwrap().unwrap();
    assert_eq!(user.get_focus(), Some(edit));
    assert!(INITIAL_FOCUS.load(Ordering::Relaxed));
    assert_eq!(user.window_data(dialog), Ok(1));
    let mut text = [0; 3];
    assert_eq!(user.get_dlg_item_text(dialog, 0x1234, &mut text), Ok(2));
    assert_eq!(&text, b"Se\0");
    assert_eq!(
        user.send_dlg_item_message(dialog, 0x1234, WM_GETTEXTLENGTH, 0, 0),
        Ok(4)
    );
    user.check_dlg_button(dialog, 5, 1).unwrap();
    assert_eq!(user.is_dlg_button_checked(dialog, 5), Ok(1));
    assert_eq!(
        user.check_dlg_button(dialog, 0x1234, 1),
        Err(Error::InvalidWindow)
    );
    assert!(user.is_window_enabled(owner));
    assert_eq!(
        user.is_dialog_message(dialog, Message::window(owner, WM_KEYDOWN, 9, 0)),
        Ok(false)
    );

    dispatch_key(&mut user, dialog, 9, true, false);
    assert_eq!(user.get_focus(), Some(push));
    dispatch_key(&mut user, dialog, 0x20, true, false);
    dispatch_key(&mut user, dialog, 0x20, false, false);
    assert_eq!(user.window_data(dialog), Ok(99));
    dispatch_key(&mut user, dialog, 9, true, false);
    assert_eq!(user.get_focus(), Some(edit));
    dispatch_key(&mut user, dialog, 9, true, true);
    assert_eq!(user.get_focus(), Some(push));
    user.destroy_window(owner).unwrap();
    assert!(NON_CLIENT_DESTROYED.load(Ordering::Relaxed));
    assert!(!user.is_window(dialog));
    assert!(!user.is_window(edit));
    assert_eq!(user.get_focus(), None);
}

#[test]
fn dialog_arrows_wrap_inside_the_group_or_go_to_the_control() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let dialog = user
        .create_dialog(
            &resources,
            RESOURCE,
            DialogSpec {
                owner: None,
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: None,
            },
        )
        .unwrap()
        .unwrap();
    let okay = user.get_dlg_item(dialog, IDOK).unwrap().unwrap();
    let edit = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    let list = user.get_dlg_item(dialog, 6).unwrap().unwrap();
    let scrollbar = user.get_dlg_item(dialog, 7).unwrap().unwrap();
    assert_eq!(user.send_message(okay, WM_GETDLGCODE, 0, 0), Ok(0));
    assert_eq!(
        user.send_message(edit, WM_GETDLGCODE, 0, 0),
        Ok(DLG_WANTARROWS | DLG_HASSETSEL)
    );
    assert_eq!(
        user.send_message(scrollbar, WM_GETDLGCODE, 0, 0),
        Ok(DLG_WANTARROWS)
    );
    user.set_window_text(edit, b"Seed").unwrap();
    user.set_focus(Some(okay)).unwrap();
    dispatch_key(&mut user, dialog, 0x27, true, false);
    assert_eq!(user.get_focus(), Some(edit));
    assert_eq!(user.send_message(edit, EM_GETSEL, 0, 0), Ok(4 << 16));
    dispatch_key(&mut user, dialog, 0x25, true, false);
    assert_eq!(user.get_focus(), Some(edit));

    user.add_listbox_string(list, b"First").unwrap();
    user.add_listbox_string(list, b"Second").unwrap();
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    user.set_focus(Some(list)).unwrap();
    dispatch_key(&mut user, dialog, 0x28, true, false);
    assert_eq!(user.get_focus(), Some(list));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    dispatch_key(&mut user, dialog, 0x28, false, false);
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    dispatch_key(&mut user, dialog, 0x09, true, true);
    assert_eq!(user.get_focus(), Some(okay));
}

#[test]
fn ordinary_windows_route_control_requested_keys_and_check_wide_radio_ids() {
    let mut user = User::new(160, 120);
    let parent_class = user
        .register_class(
            b"Parent",
            Class {
                procedure: |user, message| {
                    if message.id == WM_COMMAND {
                        user.set_window_data(message.window.unwrap(), message.wparam)
                            .unwrap();
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let parent = user
        .create_window(WindowSpec {
            class: parent_class,
            parent: None,
            rect: Rect::new(0, 0, 160, 120),
            title: b"",
            visible: true,
        })
        .unwrap();
    let custom_class = user
        .register_class(
            b"Custom",
            Class {
                procedure: |user, message| {
                    let window = message.window.unwrap();
                    if message.id == WM_GETDLGCODE {
                        return user.window_data(window).unwrap() as i32;
                    }
                    if message.id == WM_KEYDOWN {
                        let parent = user.get_parent(window).unwrap().unwrap();
                        user.set_window_data(parent, 0x10000 | message.wparam)
                            .unwrap();
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let custom = user
        .create_window(WindowSpec {
            class: custom_class,
            parent: Some(parent),
            rect: Rect::new(2, 2, 110, 20),
            title: b"",
            visible: true,
        })
        .unwrap();
    user.set_dialog_navigation(custom, true, true).unwrap();
    let first = 0x1_0001;
    let last = 0x8004_0001;
    for (row, id) in [first, last, u32::MAX].into_iter().enumerate() {
        let y = 25 + row as i32 * 20;
        let radio = user
            .create_button(ButtonSpec {
                parent,
                id,
                rect: Rect::new(2, y, 115, y + 16),
                text: b"A",
                visible: true,
                kind: ButtonKind::Radio,
            })
            .unwrap();
        user.set_dialog_navigation(radio, true, row == 2).unwrap();
        user.send_message(radio, BM_SETCHECK, 1, 0).unwrap();
    }
    user.check_radio_button(parent, first, last, last).unwrap();
    assert_eq!(user.is_dlg_button_checked(parent, first), Ok(0));
    assert_eq!(user.is_dlg_button_checked(parent, last), Ok(1));
    assert_eq!(user.is_dlg_button_checked(parent, u32::MAX), Ok(1));
    assert_eq!(
        user.check_radio_button(parent, first, last, u32::MAX),
        Err(Error::InvalidParameter)
    );

    user.set_focus(Some(custom)).unwrap();
    user.set_window_data(custom, DLG_WANTTAB as u32).unwrap();
    dispatch_key(&mut user, parent, 9, true, false);
    assert_eq!(user.get_focus(), Some(custom));
    assert_eq!(user.window_data(parent), Ok(0x10009));
    user.set_window_data(custom, DLG_WANTALLKEYS as u32)
        .unwrap();
    dispatch_key(&mut user, parent, 0x0d, true, false);
    assert_eq!(user.window_data(parent), Ok(0x1000d));
    user.set_window_data(custom, 0).unwrap();
    dispatch_key(&mut user, parent, 0x2b, true, false);
    assert_eq!(user.window_data(parent), Ok(IDOK));
    dispatch_key(&mut user, parent, 3, true, false);
    assert_eq!(user.window_data(parent), Ok(IDCANCEL));
    dispatch_key(&mut user, parent, 9, true, false);
    assert_eq!(user.get_focus(), user.get_dlg_item(parent, first).unwrap());
    let first_radio = user.get_focus().unwrap();
    let next_radio = user.get_dlg_item(parent, last).unwrap().unwrap();
    let style = user.get_window_long(first_radio, GWL_STYLE).unwrap();
    assert_eq!(user.set_window_long(first_radio, GWL_STYLE, style ^ (WS_TABSTOP | WS_BORDER)), Err(Error::Unsupported));
    assert_eq!(user.get_window_long(first_radio, GWL_STYLE), Ok(style));
    assert_eq!(user.set_window_word(first_radio, GWL_STYLE, style & !WS_TABSTOP), Ok(style));
    user.set_focus(Some(custom)).unwrap();
    dispatch_key(&mut user, parent, 9, true, false);
    assert_eq!(user.get_focus(), Some(next_radio));
    let style = user.get_window_long(next_radio, GWL_STYLE).unwrap();
    assert_eq!(user.set_window_long(next_radio, GWL_STYLE, style | WS_GROUP), Ok(style));
    dispatch_key(&mut user, parent, 0x25, true, false);
    assert_eq!(user.get_focus(), Some(next_radio));
}

#[test]
fn nested_modal_during_init_restores_explicit_focus_before_show() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let dialog = user.create_dialog(&resources, RESOURCE, DialogSpec {
        owner: None,
        units: DialogUnits::new(8, 14).unwrap(),
        procedure: Some(|user, message| {
            if message.id != WM_INITDIALOG {
                return 0;
            }
            let outer = message.window.unwrap();
            let focus = user.get_dlg_item(outer, IDOK).unwrap();
            user.set_focus(focus).unwrap();
            assert!(!user.is_window_visible(outer));

            let resources = Resources::parse(FIXTURE).unwrap();
            let result = user.dialog_box::<Error>(&resources, RESOURCE, DialogSpec {
                owner: Some(outer),
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: Some(|user, message| {
                    if message.id == WM_INITDIALOG {
                        let inner = message.window.unwrap();
                        assert!(!user.is_window_visible(inner));
                        user.end_dialog(inner, 71).unwrap();
                    }
                    0
                }),
            }, |_| panic!("The inner dialog ends before waiting"),
                |_, _| panic!("The inner dialog ends before dispatch")).unwrap();
            assert_eq!(result, Some(71));
            assert!(!user.is_window_visible(outer));
            assert_eq!(user.get_focus(), focus);
            0
        }),
    }).unwrap().unwrap();
    assert!(user.is_window_visible(dialog));
    assert_eq!(user.get_focus(), user.get_dlg_item(dialog, IDOK).unwrap());
}

#[test]
fn built_in_controls_accept_opaque_dialog_creation_data() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let template = resources.find(ResourceId::Number(5), RESOURCE).unwrap().unwrap();
    let offsets: Vec<_> = DialogTemplate::parse(template).unwrap().controls().map(|control| {
        assert!(control.creation_data.is_empty());
        control.creation_data.as_ptr() as usize - template.as_ptr() as usize
    }).collect();
    let data = [0xfe, 0, 0x84];
    let mut bytes = template.to_vec();
    for offset in offsets.into_iter().rev() {
        bytes[offset - 1] = data.len() as u8;
        bytes.splice(offset..offset, data);
    }
    let template = DialogTemplate::parse(&bytes).unwrap();
    assert!(template.controls().all(|control| control.creation_data == data));
    let mut user = User::new(720, 348);
    let dialog = user.create_dialog_from_template(&resources, template, DialogSpec {
        owner: None, units: DialogUnits::new(8, 14).unwrap(), procedure: None,
    }).unwrap();
    assert_eq!(user.children(dialog).count(), 6);
    user.set_dlg_item_text(dialog, 0x1234, b"Edit remains usable").unwrap();
    assert_eq!(user.get_window_text(user.get_dlg_item(dialog, 0x1234).unwrap().unwrap()),
        Ok(&b"Edit remains usable"[..]));
    assert_eq!(user.get_scroll_range(user.get_dlg_item(dialog, 7).unwrap().unwrap()), Ok((0, 100)));
}

#[test]
fn list_and_edit_resources_create_bordered_clients() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut bytes = 0x1000_0000u32.to_le_bytes().to_vec();
    bytes.push(3);
    for word in [0i16, 0, 60, 60] { bytes.extend(word.to_le_bytes()); }
    bytes.extend([0, 0, 0]);
    for word in [2i16, 2, 32, 30, 6] { bytes.extend(word.to_le_bytes()); }
    let style = 0x5000_0003 | WS_BORDER | WS_VSCROLL;
    bytes.extend(style.to_le_bytes());
    bytes.extend([0x83, 0, 0]);
    for word in [2i16, 34, 32, 20, 7] { bytes.extend(word.to_le_bytes()); }
    let edit_style = 0x5000_0000 | WS_BORDER | ES_NOHIDESEL;
    bytes.extend(edit_style.to_le_bytes());
    bytes.extend([0x81, b'A', 0, 0]);
    for word in [32i16, 2, 24, 50, 8] { bytes.extend(word.to_le_bytes()); }
    let aligned_style = 0x5000_0000 | WS_BORDER | ES_MULTILINE | ES_RIGHT;
    bytes.extend(aligned_style.to_le_bytes());
    bytes.extend([0x81, b'A', 0, 0]);
    let mut user = User::new(240, 160);
    let dialog = user.create_dialog_from_template(&resources, DialogTemplate::parse(&bytes).unwrap(),
        DialogSpec { owner: None, units: DialogUnits::new(4, 8).unwrap(), procedure: None }).unwrap();
    let list = user.get_dlg_item(dialog, 6).unwrap().unwrap();
    assert_eq!(user.get_window_long(list, GWL_STYLE), Ok(style));
    assert_eq!(user.get_client_rect(list), Ok(Rect::new(0, 0, 30, 28)));
    let edit = user.get_dlg_item(dialog, 7).unwrap().unwrap();
    assert_eq!(user.get_window_long(edit, GWL_STYLE), Ok(edit_style));
    assert_eq!(user.get_edit_rect(edit), Ok(Rect::new(3, 2, 28, 17)));
    let outer = user.get_window_rect(edit).unwrap();
    assert_eq!(user.client_to_screen(edit, Point::default()), Ok(Point::new(outer.left + 1, outer.top + 1)));
    assert_eq!(user.get_client_rect(edit), Ok(Rect::new(0, 0, 30, 18)));
    assert_eq!(user.set_window_word(edit, GWL_STYLE, edit_style & !WS_BORDER), Ok(edit_style));
    assert_eq!(user.get_client_rect(edit), Ok(Rect::new(0, 0, 32, 20)));
    assert_eq!(user.get_window_rect(edit), Ok(outer));
    assert_eq!(user.get_window_text(edit), Ok(&b"A"[..]));
    let aligned = user.get_dlg_item(dialog, 8).unwrap().unwrap();
    assert_eq!(user.get_window_long(aligned, GWL_STYLE), Ok(aligned_style));
    assert_eq!(user.get_window_text(aligned), Ok(&b"A"[..]));
    let changed = (aligned_style & !3) | ES_CENTER | ES_AUTOVSCROLL;
    assert_eq!(user.set_window_long(aligned, GWL_STYLE, changed), Ok(aligned_style));
    assert_eq!(user.get_window_long(aligned, GWL_STYLE), Ok(changed));
    user.set_window_text(aligned, b"A\r\nB").unwrap();
    assert_eq!(user.set_window_long(aligned, GWL_STYLE, aligned_style & !ES_MULTILINE), Err(Error::InvalidParameter));
    assert_eq!(user.get_window_long(aligned, GWL_STYLE), Ok(changed));
    assert_eq!(user.get_window_text(aligned), Ok(&b"A\r\nB"[..]));
    assert_eq!(user.set_window_long(aligned, GWL_STYLE, changed | WS_VSCROLL), Ok(changed));
    assert_eq!(user.get_window_long(aligned, GWL_STYLE), Ok(changed | WS_VSCROLL));
}

#[test]
fn numeric_scrollbar_class_creates_the_same_control_as_its_name() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let template = resources.find(ResourceId::Number(5), RESOURCE).unwrap().unwrap();
    let mut named = template.to_vec();
    let class = named.windows(b"ScrollBar\0".len())
        .position(|bytes| bytes == b"ScrollBar\0").unwrap();
    let dialog_style = u32::from_le_bytes(named[..4].try_into().unwrap()) | 3 | WS_CLIPCHILDREN;
    named[..4].copy_from_slice(&dialog_style.to_le_bytes());
    let original = u32::from_le_bytes(named[class - 4..class].try_into().unwrap());
    let bar_style = (original & !7) | 3 | WS_CLIPSIBLINGS;
    named[class - 4..class].copy_from_slice(&bar_style.to_le_bytes());
    let mut numeric = named.clone();
    numeric.splice(class..class + b"ScrollBar\0".len(), [0x84]);
    let mut user = User::new(720, 348);
    let spec = DialogSpec { owner: None, units: DialogUnits::new(8, 14).unwrap(), procedure: None };
    let named = user.create_dialog_from_template(&resources, DialogTemplate::parse(&named).unwrap(), spec).unwrap();
    let numeric = user.create_dialog_from_template(&resources, DialogTemplate::parse(&numeric).unwrap(), spec).unwrap();
    let named_bar = user.get_dlg_item(named, 7).unwrap().unwrap();
    let numeric_bar = user.get_dlg_item(numeric, 7).unwrap().unwrap();
    assert_eq!(user.get_class_name(numeric_bar), Ok(&b"SCROLLBAR"[..]));
    assert_eq!(user.get_window_rect(numeric_bar), user.get_window_rect(named_bar));
    assert_eq!(user.get_window_long(numeric, GWL_STYLE), Ok(dialog_style));
    assert_eq!(user.get_window_long(named_bar, GWL_STYLE), Ok(bar_style));
    assert_eq!(user.get_window_long(numeric_bar, GWL_STYLE), Ok(bar_style));
    user.set_scroll_range(numeric_bar, -80_000, 80_000, false).unwrap();
    user.set_scroll_pos(numeric_bar, 65_536, false).unwrap();
    assert_eq!(user.get_scroll_pos(numeric_bar), Ok(65_536));
    assert_eq!(user.get_window_long(numeric_bar, GWL_STYLE), Ok(bar_style));
}

#[test]
fn unsupported_control_rolls_back_window_and_init_can_choose_focus() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    let mut raw = resources
        .find(ResourceId::Number(5), RESOURCE)
        .unwrap()
        .unwrap()
        .to_vec();
    raw[21 + 21 + 14] = 0xfe; // The second control uses an unsupported class.
    let consume = DialogSpec {
        owner: Some(owner),
        units: DialogUnits::new(8, 14).unwrap(),
        procedure: Some(|user, message| {
            if message.id == WM_INITDIALOG {
                let dialog = message.window.unwrap();
                let button = user.get_dlg_item(dialog, 1).unwrap().unwrap();
                assert!(!user.is_window_visible(dialog));
                assert!(!user.is_window_visible(button));
                assert_eq!(user.set_capture(button), Err(Error::InvalidWindow));
                user.set_focus(Some(button)).unwrap();
                assert_eq!(user.get_focus(), Some(button));
            }
            0
        }),
    };
    let template = DialogTemplate::parse(&raw).unwrap();
    assert_eq!(
        template.controls().nth(1).unwrap().class,
        DialogControlClass::Builtin(0xfe)
    );
    assert_eq!(
        user.create_dialog_from_template(&resources, template, consume),
        Err(Error::Unsupported)
    );
    assert_eq!(user.children(WindowHandle::DESKTOP).count(), 1);
    let dialog = user
        .create_dialog(&resources, RESOURCE, consume)
        .unwrap()
        .unwrap();
    assert_eq!(user.get_focus(), user.get_dlg_item(dialog, 1).unwrap());
}

#[test]
fn application_message_filter_can_consume_and_rewrite_modal_input() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let mut direct = Message::application(WM_CHAR, u32::MAX, -123_456);
    assert!(!user.call_msg_filter(&mut direct, 17));
    assert!(user.set_windows_hook(WH_MSGFILTER, Some(|_, message, code| {
        assert_eq!((code, message.wparam, message.lparam), (17, u32::MAX, -123_456));
        message.wparam = 0x1_0001;
        true
    })).unwrap().is_none());
    let previous = user.set_windows_hook(WH_MSGFILTER, Some(|_, message, code| {
        if message.id == WM_KEYDOWN {
            assert_eq!(code, MSGF_DIALOGBOX);
            if message.wparam == 0x1b {
                return true;
            }
            assert_eq!(message.wparam, 0x58);
            message.wparam = 0x0d;
        }
        false
    })).unwrap().unwrap();
    assert!(previous(&mut user, &mut direct, 17));
    assert_eq!(direct.wparam, 0x1_0001);
    let mut sent = false;
    let result = user.dialog_box(
        &resources, RESOURCE,
        DialogSpec {
            owner: None, units: DialogUnits::new(8, 14).unwrap(),
            procedure: Some(|user, message| {
                if message.id == WM_COMMAND && matches!(message.wparam, IDOK | IDCANCEL) {
                    assert_eq!(message.wparam, IDOK);
                    user.end_dialog(message.window.unwrap(), 0x12345).unwrap();
                    return 1;
                }
                i32::from(message.id == WM_INITDIALOG)
            }),
        },
        |user| -> Result<bool, Error> {
            assert!(!sent);
            sent = true;
            user.post_key(0x1b, true)?;
            user.post_key(0x58, true)?;
            Ok(true)
        },
        |user, message| { user.dispatch_message(message).map(|_| ()) },
    ).unwrap();
    assert_eq!(result, Some(0x12345));
    assert!(user.set_windows_hook(WH_MSGFILTER, None).unwrap().is_some());
    assert!(!user.call_msg_filter(&mut direct, 17));
}

#[test]
fn modal_loop_dispatches_and_translates_input_for_available_peer_windows() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    let peer = user.create_window(WindowSpec {
        class: user.find_class(b"Owner").unwrap(), parent: None,
        rect: Rect::new(500, 60, 560, 100), title: b"Peer", visible: true,
    }).unwrap();
    user.set_keyboard_layout(Some(|key| {
        assert_eq!(key.wparam, 0x41);
        KeyTranslation::Character('a')
    }));
    user.post_message(Message::window(owner, WM_KEYDOWN, 0x42, 0)).unwrap();
    user.post_message(Message::window(peer, WM_KEYDOWN, 0x41, 39)).unwrap();
    let mut input = Vec::new();
    let result = user.dialog_box::<Error>(
        &resources, RESOURCE,
        DialogSpec { owner: Some(owner), units: DialogUnits::new(8, 14).unwrap(), procedure: None },
        |user| {
            assert!(!user.is_window_enabled(owner));
            user.end_dialog(user.get_active_window().unwrap(), 17)?;
            Ok(false)
        },
        |user, message| {
            if matches!(message.id, WM_KEYDOWN | WM_CHAR) {
                assert_eq!(message.window, Some(peer));
                input.push((message.id, message.wparam, message.lparam));
            }
            if message.id == WM_PAINT {
                return user.validate_rect(message.window.unwrap(), None);
            }
            user.dispatch_message(message).map(|_| ())
        },
    ).unwrap();
    assert_eq!(result, Some(17));
    assert_eq!(input, [(WM_KEYDOWN, 0x41, 39), (WM_CHAR, b'a' as u32, 39)]);
    assert!(user.is_window_enabled(owner));

    user.set_sys_modal_window(Some(owner)).unwrap();
    user.set_windows_hook(WH_MSGFILTER, Some(|user, message, _| {
        if message.id == WM_KEYDOWN {
            message.window = Some(user.find_window(Some(b"Owner"), Some(b"Peer")).unwrap());
        }
        false
    })).unwrap();
    let mut sent = false;
    let result = user.dialog_box::<Error>(
        &resources, RESOURCE,
        DialogSpec { owner: Some(owner), units: DialogUnits::new(8, 14).unwrap(), procedure: None },
        |user| {
            if !sent {
                sent = true;
                user.post_key(0x43, true)?;
                return Ok(true);
            }
            user.end_dialog(user.get_active_window().unwrap(), 18)?;
            Ok(false)
        },
        |user, message| {
            assert_ne!(message.id, WM_KEYDOWN);
            if message.id == WM_PAINT {
                return user.validate_rect(message.window.unwrap(), None);
            }
            user.dispatch_message(message).map(|_| ())
        },
    ).unwrap();
    assert_eq!(result, Some(18));
    assert_eq!(user.get_sys_modal_window(), Some(owner));
}

#[test]
fn modal_loop_filters_outside_input_and_restores_the_owner() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    user.set_focus(Some(owner)).unwrap();
    user.set_active_window(Some(owner)).unwrap();
    user.set_capture(owner).unwrap();
    user.post_message(Message::window(owner, WM_KEYDOWN, 0x41, 0))
        .unwrap();
    user.post_message(Message::window(owner, 0x0203, 1, 0))
        .unwrap();
    let mut painted = false;
    let result = user
        .dialog_box(
            &resources,
            RESOURCE,
            DialogSpec {
                owner: Some(owner),
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: Some(|user, msg| {
                    if msg.id == WM_SHOWWINDOW && msg.lparam == SW_PARENTOPENING {
                        user.set_dialog_message_result(msg.window.unwrap(), 0x2345_6789).unwrap();
                        return 0;
                    }
                    if msg.id == WM_SHOWWINDOW && msg.wparam == 0 && msg.lparam == 0 {
                        let dialog = msg.window.unwrap();
                        if user.window_data(dialog) == Ok(1) {
                            user.set_window_data(dialog, 2).unwrap();
                            user.end_dialog(dialog, 0x7654_3210).unwrap();
                        }
                    }
                    if msg.id == WM_COMMAND && msg.wparam == IDOK {
                        assert_eq!(msg.source_window, None);
                        let dialog = msg.window.unwrap();
                        let owner = user.get_window_owner(dialog).unwrap().unwrap();
                        assert!(user.is_window_visible(dialog));
                        assert!(!user.is_window_enabled(owner));
                        user.show_window(dialog, false).unwrap();
                        assert_eq!(user.send_message(dialog, WM_SHOWWINDOW, 1, SW_PARENTOPENING), Ok(0));
                        assert!(user.is_window_visible(dialog));
                        user.set_window_data(dialog, 1).unwrap();
                        user.end_dialog(dialog, -123456).unwrap();
                        assert_eq!(user.window_data(dialog), Ok(2));
                        assert!(user.is_window(dialog));
                        assert_eq!(user.send_message(dialog, WM_SHOWWINDOW, 1, SW_PARENTOPENING), Ok(0x2345_6789));
                        assert!(!user.is_window_visible(dialog));
                        assert!(user.is_window_enabled(owner));
                        assert_eq!(user.get_active_window(), Some(owner));
                        return 1;
                    }
                    i32::from(msg.id == WM_INITDIALOG)
                }),
            },
            |user| -> Result<bool, Error> {
                assert!(!user.is_window_enabled(owner));
                assert_eq!(user.get_capture(), None);
                user.post_key(0x0d, true)?;
                Ok(true)
            },
            |user, msg| {
                assert_eq!(msg.id, WM_PAINT);
                painted = true;
                user.dispatch_message(msg)?;
                Ok(())
            },
        )
        .unwrap();
    assert!(painted);
    assert_eq!(result, Some(-123456));
    assert!(user.is_window_enabled(owner));
    assert_eq!(user.get_focus(), Some(owner));
    assert_eq!(user.get_active_window(), Some(owner));
    assert_eq!(user.children(WindowHandle::DESKTOP).count(), 1);
    assert_eq!(user.end_dialog(owner, 0), Err(Error::InvalidWindow));
}

#[test]
fn dialog_box_disables_owner_before_creation_and_restores_it_on_veto() {
    let mut module = FIXTURE.to_vec();
    module[0x94] = 0;
    module[0x9e..0xaa].copy_from_slice(b"ModalVeto\0D\0");
    let resources = Resources::parse(&module).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    user.set_focus(Some(owner)).unwrap();
    user.set_active_window(Some(owner)).unwrap();
    user.register_class(b"ModalVeto", Class { procedure: |user, message| {
        if message.id == WM_NCCREATE {
            let owner = user.get_window_owner(message.window.unwrap()).unwrap().unwrap();
            assert!(!user.is_window_enabled(owner));
            user.set_window_data(owner, 1).unwrap();
            return 0;
        }
        user.def_dialog_proc(message)
    }}).unwrap();
    let result = user.dialog_box::<Error>(
        &resources, RESOURCE,
        DialogSpec { owner: Some(owner), units: DialogUnits::new(8, 14).unwrap(), procedure: None },
        |_| panic!("vetoed dialog cannot enter the modal loop"),
        |_, _| panic!("vetoed dialog cannot dispatch messages"),
    );
    assert_eq!(result, Err(DialogBoxError::Window(Error::InvalidParameter)));
    assert_eq!(user.window_data(owner), Ok(1));
    assert!(user.is_window_enabled(owner));
    assert_eq!(user.get_active_window(), Some(owner));
    assert_eq!(user.get_focus(), Some(owner));
    assert_eq!(user.children(WindowHandle::DESKTOP).count(), 1);
}

#[test]
fn hidden_dialog_shows_on_an_empty_queue_or_after_a_system_timer() {
    let mut module = FIXTURE.to_vec();
    module[0x93] &= !0x10;
    let resources = Resources::parse(&module).unwrap();
    for timer in [false, true] {
        let mut user = User::new(720, 348);
        user.post_message(Message::application(WM_USER, 0, 0)).unwrap();
        if timer {
            user.post_message(Message::application(WM_SYSTIMER, 0, 0)).unwrap();
            user.post_message(Message::application(WM_USER, 1, 0)).unwrap();
        }
        let mut seen = Vec::new();
        let result = user.dialog_box::<Error>(
            &resources, RESOURCE,
            DialogSpec { owner: None, units: DialogUnits::new(8, 14).unwrap(), procedure: None },
            |user| {
                assert!(!timer);
                let dialog = user.find_window(Some(b"Dialog"), Some(b"Setup")).unwrap();
                assert!(user.is_window_visible(dialog));
                assert_eq!(user.get_focus(), user.get_dlg_item(dialog, 0x1234).unwrap());
                user.end_dialog(dialog, 17)?;
                Ok(false)
            },
            |user, message| {
                if message.id == WM_PAINT {
                    user.validate_rect(message.window.unwrap(), None)?;
                    return Ok(());
                }
                if matches!(message.id, WM_USER | WM_SYSTIMER) {
                    let dialog = user.find_window(Some(b"Dialog"), Some(b"Setup")).unwrap();
                    let after_timer = message.id == WM_USER && message.wparam == 1;
                    assert_eq!(user.is_window_visible(dialog), after_timer);
                    seen.push(message.id);
                    if after_timer {
                        assert_eq!(user.get_focus(), user.get_dlg_item(dialog, 0x1234).unwrap());
                        user.end_dialog(dialog, 17)?;
                    }
                }
                Ok(())
            },
        ).unwrap();
        assert_eq!(result, Some(17));
        if timer {
            assert_eq!(seen, [WM_USER, WM_SYSTIMER, WM_USER]);
        } else {
            assert_eq!(seen, [WM_USER]);
        }
    }
}

#[test]
fn end_dialog_enables_an_initially_disabled_owner_before_hiding() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    user.enable_window(owner, false).unwrap();
    let spec = DialogSpec {
        owner: Some(owner),
        units: DialogUnits::new(8, 14).unwrap(),
        procedure: Some(|user, message| {
            let dialog = message.window.unwrap();
            let owner = user.get_window_owner(dialog).unwrap().unwrap();
            if message.id == WM_SHOWWINDOW && message.wparam == 0 && message.lparam == 0 {
                assert!(user.is_window_enabled(owner));
            }
            if message.id == WM_COMMAND && message.wparam == IDOK {
                assert!(!user.is_window_enabled(owner));
                user.end_dialog(dialog, 0x1234_5678).unwrap();
                assert!(!user.is_window_visible(dialog));
                assert_eq!(user.get_active_window(), Some(owner));
                return 1;
            }
            i32::from(message.id == WM_INITDIALOG)
        }),
    };
    let result = user.dialog_box::<Error>(
        &resources, RESOURCE, spec, |_| Ok(false), |user, message| user.dispatch_message(message).map(|_| ()),
    ).unwrap();
    assert_eq!(result, None);
    assert!(!user.is_window_enabled(owner));
    let result = user.dialog_box::<Error>(
        &resources, RESOURCE, spec,
        |user| { user.post_key(0x0d, true)?; Ok(true) },
        |user, message| user.dispatch_message(message).map(|_| ()),
    ).unwrap();
    assert_eq!(result, Some(0x1234_5678));
    assert!(user.is_window_enabled(owner));
}

#[test]
fn replacing_the_modal_popup_owner_enables_the_current_owner_before_restoring_the_original() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let original = owner(&mut user);
    let replacement = user.create_window(WindowSpec {
        class: user.find_class(b"Owner").unwrap(),
        parent: None,
        rect: Rect::new(200, 30, 300, 100),
        title: b"Replacement",
        visible: true,
    }).unwrap();
    user.enable_window(replacement, false).unwrap();
    let spec = DialogSpec {
        owner: Some(original),
        units: DialogUnits::new(8, 14).unwrap(),
        procedure: None,
    };
    let result = user.dialog_box::<Error>(
        &resources, RESOURCE, spec,
        |user| {
            let dialog = user.get_active_window().unwrap();
            let bounds = user.get_window_rect(dialog)?;
            assert_eq!(user.set_window_word(dialog, GWW_HWNDPARENT, replacement.raw()), Ok(original.raw()));
            assert_eq!(user.get_window_word(dialog, GWW_HWNDPARENT), Ok(replacement.raw()));
            assert_eq!(user.get_window_rect(dialog), Ok(bounds));
            assert!(!user.is_window_enabled(original));
            assert!(!user.is_window_enabled(replacement));
            user.end_dialog(dialog, 23)?;
            assert!(!user.is_window_enabled(original));
            assert!(user.is_window_enabled(replacement));
            assert_eq!(user.get_active_window(), Some(replacement));
            Ok(true)
        },
        |user, message| user.dispatch_message(message).map(|_| ()),
    ).unwrap();
    assert_eq!(result, Some(23));
    assert!(user.is_window_enabled(original));
    assert!(user.is_window_enabled(replacement));
}

#[test]
fn nested_modal_can_end_from_init_without_running_an_input_loop() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let outer_owner = owner(&mut user);
    user.enable_window(outer_owner, false).unwrap();
    let result = user
        .dialog_box(
            &resources,
            RESOURCE,
            DialogSpec {
                owner: Some(outer_owner),
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: Some(|user, msg| {
                    if msg.id == WM_COMMAND && msg.wparam == IDCANCEL {
                        let outer = msg.window.unwrap();
                        let old_focus = user.get_focus();
                        let resources = Resources::parse(FIXTURE).unwrap();
                        let result = user
                            .dialog_box::<Error>(
                                &resources,
                                RESOURCE,
                                DialogSpec {
                                    owner: Some(outer),
                                    units: DialogUnits::new(8, 14).unwrap(),
                                    procedure: Some(|user, msg| {
                                        if msg.id == WM_INITDIALOG {
                                            let nested = msg.window.unwrap();
                                            let outer = user.get_active_window();
                                            assert_eq!(outer, None);
                                            assert_eq!(
                                                user.get_sys_modal_window(),
                                                Some(nested)
                                            );
                                            assert!(!user.is_window_visible(nested));
                                            let button = user.get_dlg_item(nested, IDOK).unwrap();
                                            user.set_focus(button).unwrap();
                                            assert_eq!(user.get_focus(), button);
                                            user.end_dialog(nested, 0x1234_5678).unwrap();
                                            return 1;
                                        }
                                        0
                                    }),
                                },
                                |_| panic!("EndDialog completed during initialization"),
                                |_, _| panic!("EndDialog does not dispatch a paint"),
                            )
                            .unwrap();
                        assert_eq!(result, Some(0x1234_5678));
                        assert_eq!(user.get_focus(), old_focus);
                        assert_eq!(user.get_active_window(), Some(outer));
                        assert_eq!(user.get_sys_modal_window(), Some(outer));
                        assert!(user.is_window_enabled(outer));
                        user.end_dialog(outer, 77).unwrap();
                        let owner = user.get_window_owner(outer).unwrap().unwrap();
                        assert!(user.is_window_enabled(owner));
                        assert!(!user.is_window_visible(outer));
                        return 1;
                    }
                    i32::from(msg.id == WM_INITDIALOG)
                }),
            },
            |user| -> Result<bool, Error> {
                assert!(!user.is_window_enabled(outer_owner));
                user.set_sys_modal_window(user.get_active_window())?;
                user.post_key(0x1b, true)?;
                Ok(true)
            },
            |user, msg| user.dispatch_message(msg).map(|_| ()),
        )
        .unwrap();
    assert_eq!(result, Some(77));
    assert_eq!(user.get_sys_modal_window(), None);
    assert!(user.is_window_enabled(outer_owner));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.children(WindowHandle::DESKTOP).count(), 1);
}

#[test]
fn closing_dialog_restores_distinct_active_and_system_modal_windows() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let modal = owner(&mut user);
    let active = user
        .create_window(WindowSpec {
            class: user.find_class(b"Owner").unwrap(),
            parent: None,
            rect: Rect::new(30, 30, 160, 130),
            title: b"Active",
            visible: true,
        })
        .unwrap();
    user.set_focus(Some(modal)).unwrap();
    user.set_active_window(Some(active)).unwrap();
    user.set_sys_modal_window(Some(modal)).unwrap();

    let result = user.dialog_box(
        &resources,
        RESOURCE,
        DialogSpec {
            owner: Some(modal),
            units: DialogUnits::new(8, 14).unwrap(),
            procedure: Some(|user, msg| {
                if msg.id == WM_COMMAND && msg.wparam == IDOK {
                    user.end_dialog(msg.window.unwrap(), IDOK as i32).unwrap();
                    return 1;
                }
                i32::from(msg.id == WM_INITDIALOG)
            }),
        },
        |user| {
            assert_eq!(user.get_active_window(), user.get_sys_modal_window());
            user.post_key(0x0d, true)?;
            Ok(true)
        },
        |user, msg| user.dispatch_message(msg).map(|_| ()),
    );
    assert_eq!(result, Ok(Some(IDOK as i32)));
    assert_eq!(user.get_active_window(), Some(active));
    assert_eq!(user.get_sys_modal_window(), Some(modal));
    assert_eq!(user.get_focus(), Some(modal));
}

#[test]
fn dialog_translates_unhandled_keys_before_dispatch_and_consumes_navigation() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    user.set_keyboard_layout(Some(|key| match key.wparam {
        0x41 => KeyTranslation::Characters(&['x', 'y']),
        0x09 => panic!("dialog navigation must not reach the layout"),
        _ => KeyTranslation::Characters(&[]),
    }));
    let dialog = user.create_dialog(&resources, RESOURCE, DialogSpec {
        owner: None, units: DialogUnits::new(8, 14).unwrap(), procedure: None,
    }).unwrap().unwrap();
    let edit = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    let key = Message::window(edit, WM_KEYDOWN, 0x41, 0x1234_5678);
    assert!(user.is_dialog_message(dialog, key).unwrap());
    let filter = MessageFilter { window: None, range: Some((WM_CHAR, WM_CHAR)) };
    for character in ['x', 'y'] {
        let next = user.peek_message(filter, true).unwrap();
        assert_eq!((next.window, next.wparam, next.lparam), (Some(edit), character as u32, key.lparam));
        assert!(user.is_dialog_message(dialog, next).unwrap());
    }
    assert_eq!(user.get_window_text(edit), Ok(&b"xy"[..]));
    assert!(user.is_dialog_message(dialog, Message::window(edit, WM_KEYDOWN, 9, 0)).unwrap());
    assert_eq!(user.get_focus(), user.get_dlg_item(dialog, IDOK).unwrap());
    assert!(user.peek_message(filter, true).is_none());
    user.set_message_queue_capacity(1).unwrap();
    assert!(user.is_dialog_message(dialog, key).unwrap());
    assert!(user.peek_message(filter, true).is_none());
    user.set_message_queue_capacity(8).unwrap();
    let multiline = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(dialog), rect: Rect::new(0, 0, 40, 20),
        title: b"x", visible: true,
    }, dcpu32_win_user::ES_MULTILINE).unwrap();
    user.set_dialog_navigation(multiline, true, false).unwrap();
    user.set_focus(Some(multiline)).unwrap();
    let tab = Message::window(multiline, WM_KEYDOWN, 9, 0);
    assert!(user.is_dialog_message(dialog, tab).unwrap());
    assert_ne!(user.get_focus(), Some(multiline));
    assert!(user.peek_message(filter, true).is_none());
    assert_eq!(user.get_window_text(multiline), Ok(&b"x"[..]));
    user.destroy_window(dialog).unwrap();

    let mut sent = false;
    let result = user.dialog_box::<Error>(
        &resources, RESOURCE,
        DialogSpec { owner: None, units: DialogUnits::new(8, 14).unwrap(), procedure: None },
        |user| {
            let dialog = user.get_active_window().unwrap();
            if !sent {
                sent = true;
                user.post_key(0x41, true)?;
                return Ok(true);
            }
            let edit = user.get_dlg_item(dialog, 0x1234)?.unwrap();
            assert_eq!(user.get_window_text(edit), Ok(&b"xy"[..]));
            user.end_dialog(dialog, 19)?;
            Ok(false)
        },
        |user, message| {
            if message.id == WM_PAINT {
                return user.validate_rect(message.window.unwrap(), None);
            }
            user.dispatch_message(message).map(|_| ())
        },
    ).unwrap();
    assert_eq!(result, Some(19));
}

#[test]
fn modal_quit_and_adapter_failure_leave_the_outer_loop_usable() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    user.set_focus(Some(owner)).unwrap();
    let spec = DialogSpec {
        owner: Some(owner),
        units: DialogUnits::new(8, 14).unwrap(),
        procedure: Some(|user, message| {
            if message.id == WM_DESTROY {
                let owner = user.get_window_owner(message.window.unwrap()).unwrap().unwrap();
                assert!(user.is_window_enabled(owner));
                let destroyed = user.window_data(owner).unwrap();
                user.set_window_data(owner, destroyed + 1).unwrap();
            }
            i32::from(message.id == WM_INITDIALOG)
        }),
    };
    user.post_quit_message(-91);
    let quit = user
        .dialog_box::<Error>(
            &resources,
            RESOURCE,
            spec,
            |_| panic!("queued quit"),
            |_, _| panic!("queued quit"),
        )
        .unwrap();
    assert_eq!(quit, None);
    assert_eq!(user.window_data(owner), Ok(1));
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!((message.id, message.wparam as i32), (WM_QUIT, -91));
    let failed = user.dialog_box(
        &resources,
        RESOURCE,
        spec,
        |_| Err(42u32),
        |user, msg| {
            user.dispatch_message(msg).unwrap();
            Ok(())
        },
    );
    assert_eq!(failed, Err(DialogBoxError::Adapter(42)));
    assert_eq!(user.window_data(owner), Ok(2));
    let canceled = user
        .dialog_box(
            &resources,
            RESOURCE,
            spec,
            |user| -> Result<bool, Error> {
                let modal = user.get_active_window().unwrap();
                user.post_message(Message::window(modal, WM_CLOSE, 0, 0))?;
                Ok(true)
            },
            |user, msg| user.dispatch_message(msg).map(|_| ()),
        )
        .unwrap();
    assert_eq!(canceled, Some(IDCANCEL as i32));
    assert_eq!(user.window_data(owner), Ok(3));
    assert!(user.is_window_enabled(owner));
    assert_eq!(user.get_focus(), Some(owner));
    assert_eq!(user.children(WindowHandle::DESKTOP).count(), 1);
}

#[test]
fn dialog_class_filters_hover_and_hit_tests_before_the_application_callback() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let dialog = user.create_dialog(&resources, RESOURCE, DialogSpec {
        owner: None, units: DialogUnits::new(8, 14).unwrap(),
        procedure: Some(|user, msg| {
            if matches!(msg.id, WM_MOUSEMOVE | WM_NCHITTEST) {
                user.set_dialog_message_result(msg.window.unwrap(), 718).unwrap();
                return 1;
            }
            0
        }),
    }).unwrap().unwrap();
    assert_ne!(user.send_message(dialog, WM_NCHITTEST, 0, 0), Ok(718));
    assert_ne!(user.send_message(dialog, WM_MOUSEMOVE, 0, 0), Ok(718));
    user.set_capture(dialog).unwrap();
    assert_eq!(user.send_message(dialog, WM_MOUSEMOVE, 0, 0), Ok(718));
    user.release_capture();
    user.post_key(0x10, true).unwrap();
    assert_eq!(user.send_message(dialog, WM_MOUSEMOVE, 0, 0), Ok(718));
    user.post_key(0x10, false).unwrap();
    assert_ne!(user.send_message(dialog, WM_MOUSEMOVE, 0, 0), Ok(718));
}
