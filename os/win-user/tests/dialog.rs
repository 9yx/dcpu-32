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
fn named_dialog_controls_use_registered_text_handlers_and_length_messages() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut template = resources
        .find(ResourceId::Number(5), RESOURCE)
        .unwrap()
        .unwrap()
        .to_vec();
    let edit_class = 0xc8 - 0x90;
    assert_eq!(template[edit_class], 0x81);
    template.splice(edit_class..=edit_class, b"CustomNumber\0".iter().copied());
    let template = DialogTemplate::parse(&template).unwrap();

    let mut user = User::new(720, 348);
    let class = user
        .register_class(
            b"CustomNumber",
            Class {
                procedure: |user, message| {
                    let window = message.window.unwrap();
                    if message.id == WM_CREATE {
                        let parent = user.get_parent(window).unwrap().unwrap();
                        assert_eq!(user.get_dlg_item(parent, 0x1234), Ok(Some(window)));
                    }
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
            &resources,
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
}

#[test]
fn modeless_dialog_initializes_controls_and_routes_tab_and_button_input() {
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
                        WM_INITDIALOG => {
                            let edit = user.get_dlg_item(window, 0x1234).unwrap().unwrap();
                            assert_eq!(message.wparam, edit.raw());
                            assert_eq!(user.children(window).count(), 6);
                            let list = user.get_dlg_item(window, 6).unwrap().unwrap();
                            assert_eq!(user.get_class_name(list), Ok(&b"LISTBOX"[..]));
                            let scrollbar = user.get_dlg_item(window, 7).unwrap().unwrap();
                            assert_eq!(user.get_class_name(scrollbar), Ok(&b"SCROLLBAR"[..]));
                            user.set_dlg_item_text(window, 0x1234, b"Seed").unwrap();
                            1
                        }
                        WM_COMMAND if message.wparam == 1 => {
                            assert_eq!(
                                message.source_window,
                                user.get_dlg_item(window, 1).unwrap()
                            );
                            user.set_window_data(window, 99).unwrap();
                            1
                        }
                        _ => 0,
                    }
                }),
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(user.get_class_name(dialog), Ok(&b"Dialog"[..]));
    assert_eq!(user.get_parent(dialog), Ok(None));
    assert_eq!(
        user.get_window_rect(dialog),
        Ok(Rect::new(606, 37, 708, 174))
    );
    assert_eq!(
        user.map_dialog_rect(dialog, Rect::new(1, 1, 3, 5)),
        Ok(Rect::new(2, 2, 6, 9))
    );
    let edit = user.get_dlg_item(dialog, 0x1234).unwrap().unwrap();
    let push = user.get_dlg_item(dialog, 1).unwrap().unwrap();
    assert_eq!(user.get_focus(), Some(edit));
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
    raw[21 + 21 + 14] = 0x84; // The second control uses an unsupported class.
    let consume = DialogSpec {
        owner: Some(owner),
        units: DialogUnits::new(8, 14).unwrap(),
        procedure: Some(|user, message| {
            if message.id == WM_INITDIALOG {
                let button = user.get_dlg_item(message.window.unwrap(), 1).unwrap();
                user.set_focus(button).unwrap();
            }
            0
        }),
    };
    let template = DialogTemplate::parse(&raw).unwrap();
    assert_eq!(
        template.controls().nth(1).unwrap().class,
        DialogControlClass::Builtin(0x84)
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
                    if msg.id == WM_COMMAND && msg.wparam == IDOK {
                        assert_eq!(msg.source_window, None);
                        let dialog = msg.window.unwrap();
                        user.end_dialog(dialog, -123456).unwrap();
                        assert!(user.is_window(dialog));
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
    assert!(!user.is_window_enabled(outer_owner));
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
    user.set_active_window(Some(active)).unwrap();
    user.set_sys_modal_window(Some(modal)).unwrap();
    user.set_focus(Some(modal)).unwrap();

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
fn modal_quit_and_adapter_failure_leave_the_outer_loop_usable() {
    let resources = Resources::parse(FIXTURE).unwrap();
    let mut user = User::new(720, 348);
    let owner = owner(&mut user);
    user.set_focus(Some(owner)).unwrap();
    let spec = DialogSpec {
        owner: Some(owner),
        units: DialogUnits::new(8, 14).unwrap(),
        procedure: None,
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
    assert!(user.is_window_enabled(owner));
    assert_eq!(user.get_focus(), Some(owner));
    assert_eq!(user.children(WindowHandle::DESKTOP).count(), 1);
}
