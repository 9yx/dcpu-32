use dcpu32_win_user::{
    Class, ClassDcStyle, ClassHandle, Error, Message, Rect, User, WindowHandle, WindowSpec,
    GCW_CBCLSEXTRA, GCW_CBWNDEXTRA, GCW_STYLE, GWL_STYLE, GWW_HWNDPARENT, GWW_ID,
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
        Err(Error::Unsupported)
    );
    assert_eq!(user.get_class_word(parent, GCW_STYLE), Ok(0x28));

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
    assert_eq!(
        user.set_window_long(child, GWL_STYLE, 0),
        Err(Error::Unsupported)
    );
    assert_eq!(user.get_window_long(child, GWL_STYLE), Ok(0x5000_0000));
    assert_eq!(
        user.get_window_word(child, GWW_HWNDPARENT),
        Ok(parent.raw())
    );
    assert_eq!(user.set_window_word(child, GWW_ID, 0x8765_4321), Ok(0));
    assert_eq!(user.get_dlg_item(parent, 0x8765_4321), Ok(Some(child)));
    assert_eq!(user.get_window_word(child, GWW_ID), Ok(0x8765_4321));

    user.destroy_window(child).unwrap();
    let fresh = create(&mut user, class, Some(parent));
    assert_eq!(user.get_window_long(child, 4), Err(Error::InvalidWindow));
    assert_eq!(user.get_window_long(fresh, 4), Ok(0));
    assert_eq!(user.get_class_long(fresh, 5), Ok(0x1234_5678));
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
