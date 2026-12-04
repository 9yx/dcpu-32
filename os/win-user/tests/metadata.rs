use dcpu32_win_user::{
    Class, ClassDcStyle, ClassHandle, Error, Message, Rect, User, WindowHandle, WindowSpec,
    CS_DBLCLKS, CS_HREDRAW, CS_OWNDC, CS_VREDRAW, GCW_CBCLSEXTRA, GCW_CBWNDEXTRA,
    GCW_HINSTANCE, GCW_STYLE, GWL_STYLE, GWW_HWNDPARENT, GWW_ID,
    MAX_EXTRA_BYTES, WM_CREATE, WM_USER,
};

fn create(user: &mut User, class: ClassHandle, parent: Option<WindowHandle>) -> WindowHandle {
    user.create_window(WindowSpec {
        class,
        parent,
        rect: Rect::new(0, 0, 20, 20),
        title: b"",
        visible: true,
    })
    .unwrap()
}

#[test]
fn window_and_class_instances_are_independent_32_bit_fields() {
    use dcpu32_win_user::{GCW_HINSTANCE, GWW_HINSTANCE, WM_NCCREATE};

    const CLASS_INSTANCE: u32 = 0x1234_5678;
    const WINDOW_INSTANCE: u32 = 0x8765_4321;
    let mut user = User::new(120, 100);
    let class = user.register_class_fields(dcpu32_win_user::ClassSelector::IntegerAtom(42), Class { procedure: |user, message| {
        let window = message.window.unwrap();
        if matches!(message.id, WM_NCCREATE | WM_CREATE) {
            let creation = user.window_creation(window).unwrap();
            assert_eq!(user.get_class_word(window, GCW_CBCLSEXTRA), Ok(8));
            assert_eq!(user.get_class_word(window, GCW_CBWNDEXTRA), Ok(12));
            assert_eq!(user.get_class_word(window, GCW_STYLE), Ok(CS_OWNDC | CS_HREDRAW));
            assert_eq!(user.get_class_word(window, GCW_HINSTANCE), Ok(CLASS_INSTANCE));
            if creation.spec.title == b"explicit" {
                assert_eq!(creation.instance, WINDOW_INSTANCE);
                assert_eq!(user.get_window_word(window, GWW_HINSTANCE), Ok(WINDOW_INSTANCE));
            } else {
                assert_eq!(creation.instance, 0);
            }
        }
        user.def_window_proc(message)
    }}, dcpu32_win_user::ClassRegistration {
        instance: CLASS_INSTANCE, style: CS_OWNDC | CS_HREDRAW, class_bytes: 8, window_bytes: 12,
        ..Default::default()
    }).unwrap();
    assert_eq!((GCW_HINSTANCE, GWW_HINSTANCE), (-16, -6));
    let first = create(&mut user, class, None);
    let explicit = user.create_window_with_instance(WindowSpec {
        class, parent: Some(first), rect: Rect::new(0, 0, 12, 12), title: b"explicit", visible: false,
    }, WINDOW_INSTANCE).unwrap();
    assert_eq!(user.set_window_word(explicit, GWW_HINSTANCE, u32::MAX), Ok(WINDOW_INSTANCE));
    assert_eq!(user.get_window_word(explicit, GWW_HINSTANCE), Ok(u32::MAX));
    assert_eq!(user.get_window_word(first, GWW_HINSTANCE), Ok(0));
    assert_eq!(user.set_class_word(explicit, GCW_HINSTANCE, 0), Ok(CLASS_INSTANCE));
    assert_eq!(user.get_class_word(first, GCW_HINSTANCE), Ok(0));
    assert_eq!(user.get_window_word(explicit, GWW_HINSTANCE), Ok(u32::MAX));
}

#[test]
fn creation_preserves_requested_window_styles_before_visibility_and_input() {
    use dcpu32_win_user::{
        WS_CAPTION, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_DISABLED, WS_GROUP, WS_SYSMENU, WS_TABSTOP,
        WM_ENABLE, WM_NCCREATE,
    };

    const TOP_LEVEL: u32 = WS_CAPTION | WS_SYSMENU | WS_DISABLED | WS_CLIPCHILDREN;
    const CHILD: u32 = WS_GROUP | WS_TABSTOP | WS_DISABLED | WS_CLIPSIBLINGS | 0x4408;
    let mut user = User::new(120, 100);
    let class = user.register_class(b"Styled", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        assert_ne!(message.id, WM_ENABLE);
        if matches!(message.id, WM_NCCREATE | WM_CREATE) {
            let creation = user.window_creation(window).unwrap();
            let flags = if creation.spec.parent.is_some() { CHILD } else { TOP_LEVEL };
            assert_eq!(creation.style & flags, flags);
            assert_eq!(user.get_window_long(window, GWL_STYLE).unwrap() & flags, flags);
            assert!(creation.spec.visible);
            assert!(!user.is_window_visible(window));
            assert!(!user.is_window_enabled(window));
            assert_eq!(creation.control_id, creation.spec.parent.map(|_| 0x1234_5678));
        }
        user.def_window_proc(message)
    }}).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 100, 86), title: b"", visible: true,
    };
    assert_eq!(user.create_window_with_styles(spec, 0x8000_0000), Err(Error::InvalidParameter));
    let owner = user.create_window_with_styles(spec, TOP_LEVEL).unwrap();
    assert!(user.is_window_visible(owner));
    assert!(user.menu_bar_bounds(owner).is_ok());
    assert_eq!(user.set_focus(Some(owner)), Err(Error::InvalidWindow));
    let child = user.create_child_window_with_styles(WindowSpec {
        parent: Some(owner), rect: Rect::new(2, 2, 30, 20), ..spec
    }, 0x1234_5678, CHILD).unwrap();
    assert!(user.is_window_visible(child));
    assert_eq!(user.get_window_long(child, GWL_STYLE).unwrap() & CHILD, CHILD);
    let style = user.get_window_long(child, GWL_STYLE).unwrap();
    assert_eq!(user.set_window_long(child, GWL_STYLE, style ^ WS_GROUP), Ok(style));
    assert_eq!(user.get_window_long(child, GWL_STYLE), Ok(style ^ WS_GROUP));
    let style = style ^ WS_GROUP;
    let owner_style = user.get_window_long(owner, GWL_STYLE).unwrap();
    assert_eq!(user.set_window_long(owner, GWL_STYLE, owner_style & !WS_DISABLED), Ok(owner_style));
    let enabled_style = (style & !WS_DISABLED) ^ WS_CLIPSIBLINGS ^ 0x3008;
    assert_eq!(user.set_window_long(child, GWL_STYLE, enabled_style), Ok(style));
    assert_eq!(user.get_window_long(child, GWL_STYLE), Ok(enabled_style));
    user.set_focus(Some(child)).unwrap();
    assert_eq!(user.set_window_long(child, GWL_STYLE, enabled_style | WS_DISABLED), Ok(enabled_style));
    assert!(!user.is_window_enabled(child));
    assert_ne!(user.get_focus(), Some(child));
    assert_eq!(user.get_dlg_item(owner, 0x1234_5678), Ok(Some(child)));
}

#[test]
fn child_creation_exposes_32_bit_ids_to_procedures_and_controls() {
    use dcpu32_win_user::{BN_CLICKED, WM_COMMAND, WM_KEYDOWN, WM_KEYUP, WM_NCCREATE};

    const CUSTOM_ID: u32 = 0x8765_4321;
    const BUTTON_ID: u32 = 0x1234_5678;
    let mut user = User::new(120, 80);
    let class = user.register_class(b"Child IDs", Class { procedure: |user, message| {
        let window = message.window.unwrap();
        if matches!(message.id, WM_NCCREATE | WM_CREATE) {
            let creation = user.window_creation(window).unwrap();
            if let Some(parent) = creation.spec.parent {
                assert_eq!(creation.control_id, Some(CUSTOM_ID));
                assert_eq!(creation.menu, None);
                assert_eq!(user.get_window_word(window, GWW_ID), Ok(CUSTOM_ID));
                assert_eq!(user.get_dlg_item(parent, CUSTOM_ID), Ok(Some(window)));
            }
        }
        if message.id == WM_COMMAND {
            assert_eq!((message.wparam, message.lparam), (BUTTON_ID, BN_CLICKED));
            assert_eq!(message.source_window, user.get_dlg_item(window, BUTTON_ID).unwrap());
            user.set_window_data(window, message.wparam).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let spec = WindowSpec {
        class, parent: None, rect: Rect::new(0, 0, 100, 70), title: b"", visible: true,
    };
    assert_eq!(user.create_child_window(spec, 1), Err(Error::InvalidWindow));
    assert_eq!(user.create_child_window(WindowSpec { parent: Some(WindowHandle::DESKTOP), ..spec }, 1), Err(Error::InvalidWindow));
    let parent = user.create_window(spec).unwrap();
    let child = WindowSpec { parent: Some(parent), rect: Rect::new(1, 1, 35, 38), ..spec };
    for (class, id) in [
        (class, CUSTOM_ID),
        (ClassHandle::BUTTON, BUTTON_ID),
        (ClassHandle::EDIT, 0x1234_5679),
        (ClassHandle::STATIC, 0x1234_567a),
        (ClassHandle::LISTBOX, 0x1234_567b),
        (ClassHandle::SCROLLBAR, 0x1234_567c),
    ] {
        let window = user.create_child_window(WindowSpec { class, ..child }, id).unwrap();
        assert_eq!(user.get_window_word(window, GWW_ID), Ok(id));
        assert_eq!(user.get_dlg_item(parent, id), Ok(Some(window)));
    }
    let button = user.get_dlg_item(parent, BUTTON_ID).unwrap().unwrap();
    user.set_focus(Some(button)).unwrap();
    user.send_message(button, WM_KEYDOWN, 0x20, 0).unwrap();
    user.send_message(button, WM_KEYUP, 0x20, 0).unwrap();
    assert_eq!(user.window_data(parent), Ok(BUTTON_ID));
}

#[test]
fn class_and_window_slots_are_bounded_and_have_distinct_ownership() {
    let mut user = User::new(120, 80);
    let definition = Class {
        procedure: User::def_window_proc,
    };
    assert_eq!(
        user.register_class_with_extra(
            b"Extra",
            definition,
            ClassDcStyle::Own,
            MAX_EXTRA_BYTES + 1,
            4,
        ),
        Err(Error::Capacity)
    );
    let class = user
        .register_class_with_extra(b"Extra", definition, ClassDcStyle::Own, 9, 8)
        .unwrap();
    let parent = create(&mut user, class, None);
    let child = create(&mut user, class, Some(parent));
    assert_eq!(user.get_class_word(child, GCW_CBCLSEXTRA), Ok(9));
    assert_eq!(user.get_class_word(child, GCW_CBWNDEXTRA), Ok(8));
    assert_eq!(user.get_class_word(child, GCW_STYLE), Ok(0x20));
    assert_eq!(user.set_class_word(child, GCW_STYLE, 0x28), Ok(0x20));
    assert_eq!(
        user.set_class_word(child, GCW_STYLE, 8),
        Ok(0x28)
    );
    assert_eq!(user.get_class_word(parent, GCW_STYLE), Ok(8));
    let style = CS_OWNDC | CS_HREDRAW | CS_VREDRAW;
    assert_eq!(user.set_class_word(child, GCW_STYLE, style), Ok(8));
    user.set_class_double_clicks(class, true).unwrap();
    assert_eq!(user.get_class_word(parent, GCW_STYLE), Ok(style | CS_DBLCLKS));

    assert_eq!(user.set_class_long(parent, 5, 0xaabb_ccdd), Ok(0));
    assert_eq!(user.get_class_word(child, 5), Ok(0xaabb_ccdd));
    assert_eq!(user.set_class_word(child, 5, 0x1234_5678), Ok(0xaabb_ccdd));
    assert_eq!(user.get_class_long(parent, 5), Ok(0x1234_5678));
    assert_eq!(
        user.set_class_long(child, 6, 0),
        Err(Error::InvalidParameter)
    );
    assert_eq!(user.get_class_long(parent, 5), Ok(0x1234_5678));

    assert_eq!(user.set_window_data(child, 0x4433_2211), Ok(0));
    assert_eq!(user.get_window_word(child, 0), Ok(0x4433_2211));
    assert_eq!(user.get_window_long(child, 1), Ok(0x0044_3322));
    assert_eq!(user.set_window_word(child, 4, 0xf123_4567), Ok(0));
    assert_eq!(user.set_window_long(child, 4, 0xb123_4567), Ok(0xf123_4567));
    assert_eq!(user.get_window_long(parent, 4), Ok(0));
    assert_eq!(user.get_window_word(child, 5), Err(Error::InvalidParameter));
    assert_eq!(
        user.get_window_word(child, i32::MAX),
        Err(Error::InvalidParameter)
    );
    assert_eq!(user.set_window_long(child, GWL_STYLE, 0), Ok(0x5000_0000));
    assert_eq!(user.get_parent(child), Ok(None));
    assert!(!user.is_window_visible(child));
    assert_eq!(user.set_window_long(child, GWL_STYLE, 0x5000_0000), Ok(0));
    assert_eq!(user.get_parent(child), Ok(Some(parent)));
    assert_eq!(user.get_window_long(child, GWL_STYLE), Ok(0x5000_0000));
    let framed = 0x5000_0000 | dcpu32_win_user::WS_BORDER;
    assert_eq!(user.set_window_word(child, GWL_STYLE, framed), Ok(0x5000_0000));
    assert_eq!(user.get_window_long(child, GWL_STYLE), Ok(framed));
    assert_eq!(user.get_window_word(child, GWL_STYLE), Ok(framed));
    assert_eq!(user.get_window_long(child, GWW_HWNDPARENT), Ok(parent.raw()));
    assert_eq!(user.set_window_long(parent, GWW_ID, 12), Err(Error::InvalidParameter));
    assert_eq!(
        user.get_window_word(child, GWW_HWNDPARENT),
        Ok(parent.raw())
    );
    assert_eq!(user.set_window_long(child, GWW_ID, 0x8765_4321), Ok(0));
    assert_eq!(user.get_dlg_item(parent, 0x8765_4321), Ok(Some(child)));
    assert_eq!(user.get_window_word(child, GWW_ID), Ok(0x8765_4321));

    user.destroy_window(child).unwrap();
    let fresh = create(&mut user, class, Some(parent));
    assert_eq!(user.get_window_long(child, 4), Err(Error::InvalidWindow));
    assert_eq!(user.get_window_long(fresh, 4), Ok(0));
    assert_eq!(user.get_class_long(fresh, 5), Ok(0x1234_5678));
    assert_eq!(user.set_class_long(fresh, GCW_HINSTANCE, 0xabcd_9876), Ok(0));
    assert_eq!(user.get_class_word(parent, GCW_HINSTANCE), Ok(0xabcd_9876));
    assert_eq!(user.get_class_long(parent, GCW_HINSTANCE), Ok(0xabcd_9876));
}

fn initial(user: &mut User, message: Message) -> i32 {
    match message.id {
        WM_USER => 12_345,
        _ => user.def_window_proc(message),
    }
}

fn subclass(user: &mut User, message: Message) -> i32 {
    user.call_window_proc(initial, message) + i32::from(message.id == WM_USER)
}

fn class_override(user: &mut User, message: Message) -> i32 {
    match message.id {
        WM_CREATE => {
            user.set_window_data(message.window.unwrap(), 0xfedc_ba98)
                .unwrap();
            0
        }
        WM_USER => -44_444,
        _ => user.def_window_proc(message),
    }
}

#[test]
fn subclassing_changes_live_dispatch_and_class_replacement_affects_new_windows() {
    let mut user = User::new(120, 80);
    let class = user
        .register_class(b"Subclass", Class { procedure: initial })
        .unwrap();
    let one = create(&mut user, class, None);
    let two = create(&mut user, class, None);
    let old = user.set_window_procedure(one, subclass).unwrap();
    assert_eq!(user.send_message(one, WM_USER, 0, 0), Ok(12_346));
    assert_eq!(user.send_message(two, WM_USER, 0, 0), Ok(12_345));
    let old_class = user.set_class_procedure(one, class_override).unwrap();
    let three = create(&mut user, class, None);
    assert_eq!(user.window_data(three), Ok(0xfedc_ba98));
    assert_eq!(user.send_message(three, WM_USER, 0, 0), Ok(-44_444));
    assert_eq!(user.send_message(two, WM_USER, 0, 0), Ok(12_345));
    assert_eq!(user.send_message(one, WM_USER, 0, 0), Ok(12_346));
    let query = Message::window(two, WM_USER, 0, 0);
    assert_eq!(user.call_window_proc(old_class, query), 12_345);
    let current_class = user.get_class_procedure(two).unwrap();
    assert_eq!(user.call_window_proc(current_class, query), -44_444);
    let current = user.set_window_procedure(one, old).unwrap();
    let restored = user.get_window_procedure(one).unwrap();
    assert_eq!(user.call_window_proc(current, query), 12_346);
    assert_eq!(user.call_window_proc(restored, query), 12_345);
    assert_eq!(user.send_message(one, WM_USER, 0, 0), Ok(12_345));
}

#[test]
fn builtin_class_longs_apply_to_future_controls_and_reset_at_task_exit() {
    use dcpu32_gdi::{DeviceProfile, Gdi};
    use dcpu32_win_user::{resources::ResourceId, ClassLong, GCL_MENUNAME, GCL_WNDPROC};

    fn replacement(user: &mut User, message: Message) -> i32 {
        if message.id == WM_USER {
            return -44_444;
        }
        user.def_window_proc(message)
    }

    let mut user = User::new(120, 80);
    let class = user.register_class(b"Builtin owner", Class { procedure: User::def_window_proc }).unwrap();
    let owner = create(&mut user, class, None);
    assert_eq!((GCL_MENUNAME, GCL_WNDPROC), (-8, -24));
    assert!(matches!(user.get_class_long_value(owner, GCL_MENUNAME), Ok(ClassLong::MenuName(None))));
    let mut gdi = Gdi::new();
    let mut pixels = vec![0; 120 * 80];
    let bitmap = gdi.create_bitmap(120, 80, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    for class in [ClassHandle::EDIT, ClassHandle::BUTTON, ClassHandle::STATIC, ClassHandle::DIALOG,
                  ClassHandle::LISTBOX, ClassHandle::SCROLLBAR] {
        let old = create(&mut user, class, Some(owner));
        assert_eq!(user.set_class_long(old, GCL_MENUNAME, u32::MAX), Ok(0));
        let default = user.set_class_procedure(old, replacement).unwrap();
        let new = create(&mut user, class, Some(owner));
        assert!(matches!(user.get_class_long_value(new, GCL_MENUNAME),
                         Ok(ClassLong::MenuName(Some(ResourceId::Number(u32::MAX))))));
        let message = |window| Message::window(window, WM_USER, 0, 0);
        assert_eq!(user.dispatch_message_on_display(message(new), &mut gdi, display), Ok(-44_444));
        assert_ne!(user.dispatch_message_on_display(message(old), &mut gdi, display), Ok(-44_444));
        assert_ne!(user.call_window_proc(default, message(new)), -44_444);
        let Ok(ClassLong::Procedure(selected)) = user.get_class_long_value(old, GCL_WNDPROC) else {
            panic!("expected the current class procedure");
        };
        assert_eq!(user.call_window_proc(selected, message(old)), -44_444);
        assert_eq!(user.get_class_long(old, GCL_WNDPROC), Err(Error::Unsupported));
        let changed = user.set_class_procedure(old, default).unwrap();
        assert_eq!(user.call_window_proc(changed, message(new)), -44_444);
        assert_eq!(user.dispatch_message_on_display(message(new), &mut gdi, display), Ok(-44_444));
        let restored = create(&mut user, class, Some(owner));
        assert_ne!(user.dispatch_message_on_display(message(restored), &mut gdi, display), Ok(-44_444));
        for window in [old, new, restored] {
            user.destroy_window(window).unwrap();
        }
    }
    let desktop = WindowHandle::DESKTOP;
    assert!(matches!(user.get_class_long_value(desktop, 0), Err(Error::InvalidParameter)));
    let default = user.set_class_procedure(desktop, replacement).unwrap();
    let query = Message::window(desktop, WM_USER, 0, 0);
    let selected = user.get_class_procedure(desktop).unwrap();
    assert_eq!(user.call_window_proc(selected, query), -44_444);
    assert_ne!(user.dispatch_message(query), Ok(-44_444));
    assert_eq!(user.replace_class_menu_name(desktop, ResourceId::Name(b"Desktop"), &mut []), Ok(None));
    assert!(matches!(user.get_class_long_value(desktop, GCL_MENUNAME),
                     Ok(ClassLong::MenuName(Some(ResourceId::Name(b"Desktop"))))));
    user.terminate_task_windows().unwrap();
    assert_eq!(user.get_class_menu_name(desktop), Ok(None));
    assert!(core::ptr::fn_addr_eq(user.get_class_procedure(desktop).unwrap(), default));
    assert!(matches!(user.get_class_long_value(owner, GCL_WNDPROC), Err(Error::InvalidWindow)));
}

#[test]
fn class_words_share_state_and_bound_storage_for_registered_and_builtin_classes() {
    use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi, Point};
    use dcpu32_win_user::{resources::{ResourceId, Resources}, COLOR_WINDOW, CS_CLASSDC,
        GCW_HBRBACKGROUND, GCW_HCURSOR, GCW_HICON};

    let mut user = User::new(120, 80);
    let definition = Class { procedure: User::def_window_proc };
    let owner = user.register_class(b"Class word owner", definition).unwrap();
    let owner = create(&mut user, owner, None);
    let custom = user.register_class(b"Class word control", definition).unwrap();
    let cursors = Resources::parse(include_bytes!("fixtures/cursor-resource.ne")).unwrap();
    let icons = Resources::parse(include_bytes!("fixtures/icon-resource.ne")).unwrap();
    let cursor = user.load_cursor(Some(&cursors), None, ResourceId::Name(b"pointer")).unwrap().unwrap();
    let icon = user.load_icon(Some(&icons), None, ResourceId::Name(b"GLYPH"), DeviceProfile::MemoryRgb)
        .unwrap().unwrap();
    let mut pixels = vec![0; 120 * 80];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 80, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    for class in [custom, ClassHandle::EDIT] {
        let old = create(&mut user, class, Some(owner));
        let fields = [
            (GCW_HINSTANCE, 0x8765_4321, 0),
            (GCW_HBRBACKGROUND, COLOR_WINDOW as u32 + 1, 0),
            (GCW_HCURSOR, cursor.raw(), 0),
            (GCW_HICON, icon.raw(), 0),
            (GCW_CBCLSEXTRA, 8, 0),
            (GCW_CBWNDEXTRA, 8, 4),
            (GCW_STYLE, CS_CLASSDC, 0),
        ];
        for (index, value, previous) in fields {
            assert_eq!(user.set_class_word(old, index, value), Ok(previous));
        }
        let new = create(&mut user, class, Some(owner));
        for (index, value, _) in fields {
            assert_eq!(user.get_class_word(new, index), Ok(value));
        }
        assert_eq!(user.set_class_word(new, GCW_HCURSOR, u32::MAX), Err(Error::InvalidResource));
        assert_eq!(user.get_class_word(old, GCW_HCURSOR), Ok(cursor.raw()));
        assert_eq!(user.set_class_word(new, GCW_HICON, u32::MAX), Err(Error::InvalidResource));
        assert_eq!(user.get_class_word(old, GCW_HICON), Ok(icon.raw()));
        assert_eq!(user.set_class_word(new, GCW_CBCLSEXTRA, MAX_EXTRA_BYTES + 1), Err(Error::Capacity));
        assert_eq!(user.set_class_word(new, GCW_CBWNDEXTRA, MAX_EXTRA_BYTES + 1), Err(Error::Capacity));
        assert_eq!(user.get_class_word(old, GCW_CBCLSEXTRA), Ok(8));
        assert_eq!(user.get_class_word(old, GCW_CBWNDEXTRA), Ok(8));
        assert_eq!(user.set_class_word(old, 4, u32::MAX), Ok(0));
        assert_eq!(user.get_class_word(new, 4), Ok(u32::MAX));
        assert_eq!(user.set_class_word(old, GCW_CBCLSEXTRA, 4), Ok(8));
        assert_eq!(user.get_class_word(new, 4), Err(Error::InvalidParameter));
        assert_eq!(user.set_class_word(old, GCW_CBCLSEXTRA, 8), Ok(4));
        assert_eq!(user.get_class_word(new, 4), Ok(0));
        assert_eq!(user.set_window_long(old, 4, 17), Err(Error::InvalidParameter));
        assert_eq!(user.set_window_long(new, 4, 17), Ok(0));
        let dc = user.get_dc(Some(new), &mut gdi, display).unwrap();
        assert_eq!(user.release_dc(Some(new), dc, &mut gdi), Ok(true));
        assert_eq!(user.get_dc(Some(old), &mut gdi, display), Ok(dc));
        assert_eq!(user.release_dc(Some(old), dc, &mut gdi), Ok(true));
        for window in [old, new] {
            user.destroy_window(window).unwrap();
        }
    }

    let desktop = WindowHandle::DESKTOP;
    user.terminate_task_windows().unwrap();
    let brush = gdi.create_solid_brush(ColorRef::WHITE).unwrap();
    assert_eq!(user.set_class_background_brush(ClassHandle::DESKTOP, Some(brush), &gdi), Ok(None));
    assert_eq!(user.get_class_word(desktop, GCW_HBRBACKGROUND), Ok(brush.raw()));
    user.invalidate_rect(desktop, None, true).unwrap();
    user.paint(desktop, &mut gdi, display, |_, _, _| Ok(())).unwrap();
    assert_eq!(gdi.get_pixel(display, Point::new(119, 79)), Ok(ColorRef::WHITE));
}

#[test]
fn caption_field_exchanges_local_handles_and_normal_text_updates_release_old_storage() {
    use dcpu32_win_user::GWW_HWNDTEXT;

    let mut user = User::new(120, 80);
    let class = user.register_class(b"Caption", Class { procedure: User::def_window_proc }).unwrap();
    let first = create(&mut user, class, None);
    let second = create(&mut user, class, None);
    assert_eq!(GWW_HWNDTEXT, -10);
    assert_eq!(user.get_window_word(first, GWW_HWNDTEXT), Ok(0));
    user.set_window_text(first, b"Original").unwrap();
    let original = user.window_caption(first).unwrap().unwrap();
    assert_eq!(user.get_window_word(first, GWW_HWNDTEXT), Ok(original.raw()));
    assert_eq!(user.caption_text(original), Ok(&b"Original"[..]));
    let next = user.create_caption(b"Shared").unwrap();
    assert_eq!(user.set_window_word(first, GWW_HWNDTEXT, next.raw()), Ok(original.raw()));
    assert_eq!(user.set_window_word(first, GWW_HWNDTEXT, u32::MAX), Err(Error::InvalidResource));
    assert_eq!(user.get_window_word(first, GWW_HWNDTEXT), Ok(next.raw()));
    assert_eq!(user.caption_text(original), Ok(&b"Original"[..]));
    user.free_caption(original).unwrap();
    assert_eq!(user.caption_text(original), Err(Error::InvalidResource));

    assert_eq!(user.set_window_caption(second, Some(next)), Ok(None));
    assert_eq!(user.free_caption(next), Err(Error::InvalidParameter));
    user.set_window_text(first, b"Changed").unwrap();
    let changed = user.window_caption(first).unwrap().unwrap();
    assert_ne!(changed, next);
    assert_eq!(user.get_window_text(second), Ok(&b"Shared"[..]));
    user.set_window_text(first, b"Ordinary replacement").unwrap();
    assert_eq!(user.caption_text(changed), Err(Error::InvalidResource));
    assert_eq!(user.get_window_text(first), Ok(&b"Ordinary replacement"[..]));
    user.destroy_window(second).unwrap();
    assert_eq!(user.caption_text(next), Err(Error::InvalidResource));

    let last = user.get_window_word(first, GWW_HWNDTEXT).unwrap();
    assert_eq!(user.set_window_word(first, GWW_HWNDTEXT, 0), Ok(last));
    assert_eq!(user.get_window_text(first), Ok(&b""[..]));
    let orphan = user.create_caption(b"Task-owned").unwrap();
    user.terminate_task_windows().unwrap();
    assert_eq!(user.caption_text(orphan), Err(Error::InvalidResource));
    assert_ne!(user.create_caption(b"Next task").unwrap(), orphan);
}

#[test]
fn parent_word_rebases_children_and_changes_popup_ownership_without_cycles() {
    let mut user = User::new(120, 80);
    let class = user.register_class(b"Reparent", Class { procedure: User::def_window_proc }).unwrap();
    let a = create(&mut user, class, None);
    let b = user.create_window(WindowSpec {
        class, parent: None, rect: Rect::new(34, 24, 114, 76), title: b"B", visible: true,
    }).unwrap();
    let child = create(&mut user, class, Some(a));
    let descendant = create(&mut user, class, Some(child));
    let bounds = user.get_window_rect(child).unwrap();
    let descendant_bounds = user.get_window_rect(descendant).unwrap();
    assert_eq!(user.set_window_word(child, GWW_HWNDPARENT, b.raw()), Ok(a.raw()));
    assert_eq!(user.get_parent(child), Ok(Some(b)));
    assert_eq!(user.get_window_rect(child), Ok(bounds));
    assert_eq!(user.get_window_rect(descendant), Ok(descendant_bounds));
    assert_eq!(user.set_window_word(child, GWW_HWNDPARENT, descendant.raw()), Err(Error::InvalidParameter));
    assert_eq!(user.get_parent(child), Ok(Some(b)));
    assert_eq!(user.set_window_word(child, GWW_HWNDPARENT, 0), Ok(b.raw()));
    assert_eq!(user.get_parent(child), Ok(None));
    assert_eq!(user.get_window_rect(child), Ok(bounds));
    assert_eq!(user.get_window_rect(descendant), Ok(descendant_bounds));

    let popup = user.create_popup_window(WindowSpec {
        class, parent: None, rect: Rect::new(2, 2, 15, 15), title: b"P", visible: false,
    }, Some(a)).unwrap();
    assert_eq!(user.set_window_word(popup, GWW_HWNDPARENT, b.raw()), Ok(a.raw()));
    assert_eq!(user.get_window_owner(popup), Ok(Some(b)));
    assert_eq!(user.set_window_parent(b, Some(popup)), Err(Error::InvalidParameter));
    user.destroy_window(a).unwrap();
    assert!(user.is_window(popup));
    user.destroy_window(b).unwrap();
    assert!(!user.is_window(popup));
    assert!(user.is_window(child));
}

#[test]
fn parent_word_leaves_tiling_fullscreen_and_icon_modes_before_attaching() {
    use dcpu32_win_user::{ShowWindowMode, TileColumn};

    let mut user = User::new(240, 160);
    let class = user.register_class(b"Layout reparent", Class { procedure: User::def_window_proc }).unwrap();
    let normal = Rect::new(8, 11, 58, 61);
    let make = |user: &mut User| user.create_window(WindowSpec {
        class, parent: None, rect: normal, title: b"", visible: false,
    }).unwrap();
    let parent = make(&mut user);
    user.show_window(parent, true).unwrap();
    let tiled = make(&mut user);
    let peer = make(&mut user);
    user.show_window_mode(tiled, ShowWindowMode::Column(TileColumn::Rightmost)).unwrap();
    user.show_window_mode(peer, ShowWindowMode::Column(TileColumn::Rightmost)).unwrap();
    let before = user.get_window_rect(tiled).unwrap();
    let peer_before = user.get_window_rect(peer).unwrap();
    assert_eq!(user.set_window_word(tiled, GWW_HWNDPARENT, parent.raw()), Ok(0));
    assert_eq!(user.get_window_rect(tiled), Ok(before));
    let expanded = user.get_window_rect(peer).unwrap();
    assert_eq!((expanded.left, expanded.right), (peer_before.left, peer_before.right));
    assert!(expanded.top <= peer_before.top && expanded.bottom >= peer_before.bottom);
    assert!(expanded.bottom - expanded.top > peer_before.bottom - peer_before.top);
    user.destroy_window(tiled).unwrap();
    user.destroy_window(peer).unwrap();

    let fullscreen = make(&mut user);
    user.show_window_mode(fullscreen, ShowWindowMode::Fullscreen).unwrap();
    assert!(user.is_fullscreen(fullscreen));
    assert_eq!(user.set_window_word(fullscreen, GWW_HWNDPARENT, parent.raw()), Ok(0));
    assert!(!user.is_fullscreen(fullscreen));
    assert_eq!(user.get_window_rect(fullscreen), Ok(normal));
    assert_eq!(user.get_parent(fullscreen), Ok(Some(parent)));

    let iconic = make(&mut user);
    user.show_window_mode(iconic, ShowWindowMode::IconSlot(1)).unwrap();
    assert!(user.is_iconic(iconic));
    assert_eq!(user.set_window_word(iconic, GWW_HWNDPARENT, parent.raw()), Ok(0));
    assert!(!user.is_iconic(iconic));
    assert_eq!(user.get_window_rect(iconic), Ok(normal));

    user.set_convert_window_height(16).unwrap();
    let convert = user.create_convert_window(class, 0).unwrap();
    let reserved = user.get_window_rect(convert).unwrap();
    assert_eq!(user.set_window_word(convert, GWW_HWNDPARENT, parent.raw()), Ok(0));
    assert_eq!(user.get_window_owner(convert), Ok(Some(parent)));
    assert_eq!(user.get_window_rect(convert), Ok(reserved));
    user.show_convert_window(convert, 4).unwrap();
    assert!(user.is_window_visible(convert));
}
