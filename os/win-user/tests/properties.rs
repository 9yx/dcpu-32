use dcpu32_win_user::{
    Class, ClassHandle, Error, Message, PropertyKey::*, Rect, User, WindowHandle, WindowSpec,
    MAX_PROPERTIES, MAX_PROPERTY_NAME_BYTES, WM_DESTROY,
};

fn window(user: &mut User, class: ClassHandle) -> WindowHandle {
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 20, 20),
        title: b"",
        visible: false,
    })
    .unwrap()
}

#[test]
fn keys_preserve_original_spelling_and_full_values() {
    let mut user = User::new(40, 40);
    let class = user
        .register_class(
            b"Props",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let first = window(&mut user, class);
    let second = window(&mut user, class);
    user.set_prop(first, Name(b"Id\xe4"), 1).unwrap();
    user.set_prop(first, Name(b"ID\xc4"), 0xf123_4567).unwrap();
    user.set_prop(second, Name(b"ID\xc4"), 0).unwrap();
    user.set_prop(first, Name(b"#00042"), 2).unwrap();
    assert_eq!(user.get_prop(first, IntegerAtom(42)), Ok(Some(2)));
    assert_eq!(user.get_prop(second, Name(b"id\xe4")), Ok(Some(0)));
    assert_eq!(
        user.remove_prop(first, Name(b"id\xc4")),
        Ok(Some(0xf123_4567))
    );
    assert_eq!(user.get_prop(first, Name(b"id\xe4")), Ok(None));
    assert_eq!(
        user.enum_props(second, |_, handle, name, value| {
            assert_eq!((handle, name, value), (second, b"Id\xe4".as_slice(), 0));
            -77_777
        }),
        Ok(-77_777)
    );
    assert_eq!(
        user.enum_props(first, |_, _, name, _| {
            assert_eq!(name, b"#42");
            1
        }),
        Ok(1)
    );
    assert_eq!(user.remove_prop(first, IntegerAtom(42)), Ok(Some(2)));
    assert_eq!(
        user.enum_props(first, |_, _, _, _| panic!("empty list")),
        Ok(0)
    );
}

#[test]
fn enumeration_observes_reentrant_removal_and_stops_on_zero() {
    let mut user = User::new(40, 40);
    let handle = WindowHandle::DESKTOP;
    user.set_prop(handle, Name(b"First"), 1).unwrap();
    user.set_prop(handle, Name(b"Second"), 2).unwrap();
    user.set_prop(handle, Name(b"Third"), 3).unwrap();
    assert_eq!(
        user.enum_props(handle, |_, _, name, _| {
            assert_eq!(name, b"First");
            0
        }),
        Ok(0)
    );

    let mut seen = Vec::new();
    assert_eq!(
        user.enum_props(handle, |user, handle, name, value| {
            seen.push(value);
            if name == b"First" {
                user.remove_prop(handle, Name(name)).unwrap();
                user.remove_prop(handle, Name(b"Second")).unwrap();
                user.set_prop(handle, Name(b"Later"), 4).unwrap();
            }
            value as i32
        }),
        Ok(3)
    );
    assert_eq!(seen, [1, 3]);
    seen.clear();
    user.enum_props(handle, |_, _, _, value| {
        seen.push(value);
        1
    })
    .unwrap();
    assert_eq!(seen, [3, 4]);
}

#[test]
fn compudata_enumeration_ignores_zero_and_preserves_wide_callback_results() {
    let mut user = User::new(40, 40);
    let window = WindowHandle::DESKTOP;
    assert_eq!(user.enum_props_oem(window, |_, _, _, _| panic!("empty list")), Ok(0));
    user.set_prop(window, Name(b"First"), 0).unwrap();
    user.set_prop(window, IntegerAtom(42), 0x8123_4567).unwrap();

    let mut seen = Vec::new();
    let result = user.enum_props_oem(window, |_, handle, name, value| {
        assert_eq!(handle, window);
        seen.push((name.to_vec(), value));
        value as i32
    });
    assert_eq!(seen, [(b"First".to_vec(), 0), (b"#42".to_vec(), 0x8123_4567)]);
    assert_eq!(result, Ok(0x8123_4567_u32 as i32));
}

fn check_destroy(user: &mut User, message: Message) -> i32 {
    if message.id == WM_DESTROY {
        let handle = message.window.unwrap();
        assert_eq!(user.get_prop(handle, IntegerAtom(1)), Ok(Some(0xdead_beef)));
    }
    User::def_window_proc(user, message)
}

#[test]
fn destroying_window_reclaims_capacity_after_destroy_callback() {
    let mut user = User::new(40, 40);
    let class = user
        .register_class(
            b"Destroy",
            Class {
                procedure: check_destroy,
            },
        )
        .unwrap();
    let first = window(&mut user, class);
    for atom in 1..=MAX_PROPERTIES as u32 {
        user.set_prop(first, IntegerAtom(atom), 0xdead_beef)
            .unwrap();
    }
    let second = window(&mut user, class);
    assert_eq!(
        user.set_prop(second, Name(b"Free slot"), 1),
        Err(Error::Capacity)
    );
    user.set_prop(first, IntegerAtom(2), 9).unwrap();
    assert_eq!(
        user.enum_props(first, |user, handle, _, _| {
            user.destroy_window(handle).unwrap();
            1
        }),
        Ok(1)
    );
    assert_eq!(
        user.get_prop(first, IntegerAtom(1)),
        Err(Error::InvalidWindow)
    );
    for atom in 1..=MAX_PROPERTIES as u32 {
        user.set_prop(second, IntegerAtom(atom), atom).unwrap();
    }
}

#[test]
fn property_decimal_names_use_oem_word_accumulation() {
    let mut user = User::new(40, 40);
    let window = WindowHandle::DESKTOP;
    user.set_prop(window, Name(b"#65578"), 1).unwrap();
    assert_eq!(user.get_prop(window, IntegerAtom(42)), Ok(Some(1)));
    assert_eq!(user.get_prop(window, IntegerAtom(65578)), Err(Error::InvalidParameter));
    user.set_prop(window, IntegerAtom(42), 2).unwrap();
    assert_eq!(user.get_prop(window, Name(b"#4294967338")), Ok(Some(2)));
    assert_eq!(user.remove_prop(window, Name(b"#4294967338")), Ok(Some(2)));
    assert_eq!(user.get_prop(window, IntegerAtom(42)), Ok(None));

    user.set_prop(window, Name(b"#65578x"), 3).unwrap();
    assert_eq!(user.get_prop(window, Name(b"#65578X")), Ok(Some(3)));
    assert_eq!(user.get_prop(window, IntegerAtom(42)), Ok(None));
    assert_eq!(user.set_prop(window, Name(b"#65536"), 1), Err(Error::InvalidParameter));
    assert_eq!(user.set_prop(window, Name(b"#114688"), 1), Err(Error::InvalidParameter));
}

#[test]
fn property_names_obey_limits() {
    let mut user = User::new(40, 40);
    let handle = WindowHandle::DESKTOP;
    let long = [b'x'; MAX_PROPERTY_NAME_BYTES + 1];
    for invalid in [
        Name(b""),
        Name(b"bad\0key"),
        Name(&long),
        Name(b"#"),
        Name(b"#49152"),
        IntegerAtom(0),
        IntegerAtom(0xc000),
        IntegerAtom(u32::MAX),
    ] {
        assert_eq!(
            user.set_prop(handle, invalid, 0),
            Err(Error::InvalidParameter)
        );
        assert_eq!(user.get_prop(handle, invalid), Err(Error::InvalidParameter));
        assert_eq!(
            user.remove_prop(handle, invalid),
            Err(Error::InvalidParameter)
        );
    }
    user.set_prop(handle, Name(&long[..MAX_PROPERTY_NAME_BYTES]), 1)
        .unwrap();
    user.set_prop(handle, IntegerAtom(0xbfff), 2).unwrap();
    assert_eq!(user.get_prop(handle, Name(b"#49151")), Ok(Some(2)));
}
