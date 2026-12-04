use dcpu32_win_user::{
    load_accelerators,
    rects::*,
    resources::{load_string, InvalidResource, ResourceId, Resources},
    Class, Error, KeyModifiers, Message, Point, Rect, User, WindowSpec, WM_CHAR, WM_COMMAND,
    WM_KEYDOWN, WM_KEYUP, WM_SYSCHAR, WM_SYSKEYDOWN,
};

const MODULE: &[u8; 368] = include_bytes!("fixtures/string-table.ne");

#[test]
fn ne_strings_use_pascal_lengths_and_a_terminated_caller_buffer() {
    let resources = Resources::parse(MODULE).unwrap();
    let mut output = [0xff; 16];
    assert_eq!(load_string(&resources, 0, &mut output), Ok(9));
    assert_eq!(&output[..11], b"Workspace\0\xff");
    assert_eq!(load_string(&resources, 16, &mut output[..4]), Ok(3));
    assert_eq!(&output[..4], b"Sec\0");
    assert_eq!(load_string(&resources, 255, &mut output), Ok(0));
    assert_eq!(output[0], 0);
    assert_eq!(load_string(&resources, 0, &mut []), Ok(0));
    assert_eq!(
        resources.find(ResourceId::Name(b"type"), ResourceId::Name(b"x")),
        Ok(Some(&b"Test"[..]))
    );
}

#[test]
fn bad_directory_extents_and_bad_string_lengths_are_rejected() {
    let mut data = *MODULE;
    data[138..140].copy_from_slice(&u16::MAX.to_le_bytes());
    let resources = Resources::parse(&data).unwrap();
    assert_eq!(
        load_string(&resources, 0, &mut [0; 20]),
        Err(InvalidResource)
    );
    data = *MODULE;
    data[248] = 0xff;
    let resources = Resources::parse(&data).unwrap();
    assert_eq!(
        load_string(&resources, 0, &mut [0; 20]),
        Err(InvalidResource)
    );
    assert!(Resources::parse(&MODULE[..170]).is_err());
    data = *MODULE;
    data[162..164].copy_from_slice(&2u16.to_le_bytes());
    let resources = Resources::parse(&data).unwrap();
    assert_eq!(
        resources.find(ResourceId::Name(b"type"), ResourceId::Name(b"x")),
        Err(InvalidResource)
    );
}

#[test]
fn accelerator_messages_match_distinct_input_types_and_dispatch_synchronously() {
    let resources = Resources::parse(MODULE).unwrap();
    let table = load_accelerators(&resources, ResourceId::Number(1))
        .unwrap()
        .unwrap();
    assert!(load_accelerators(&resources, ResourceId::Number(2))
        .unwrap()
        .is_none());

    let mut user = User::new(50, 50);
    let class = user
        .register_class(
            b"Commands",
            Class {
                procedure: |user, message| {
                    if message.id == WM_COMMAND {
                        assert_eq!(message.lparam, 1 << 16);
                        user.set_window_data(message.window.unwrap(), message.wparam)
                            .unwrap();
                        return 0;
                    }
                    user.def_window_proc(message)
                },
            },
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 20, 20),
            title: b"Commands",
            visible: false,
        })
        .unwrap();
    let no_modifiers = KeyModifiers::default();
    for (event, key, modifiers, expected) in [
        (WM_CHAR, u32::from(b'c'), no_modifiers, Some(1)),
        (WM_KEYDOWN, u32::from(b'c'), no_modifiers, None),
        (
            WM_KEYUP,
            u32::from(b'Q'),
            KeyModifiers {
                control: true,
                shift: false,
            },
            None,
        ),
        (WM_KEYDOWN, u32::from(b'Q'), no_modifiers, None),
        (
            WM_KEYDOWN,
            u32::from(b'Q'),
            KeyModifiers {
                control: true,
                shift: false,
            },
            Some(3),
        ),
        (
            WM_KEYDOWN,
            0x70,
            KeyModifiers {
                control: false,
                shift: true,
            },
            Some(4),
        ),
        (
            WM_KEYDOWN,
            0x10070,
            KeyModifiers {
                control: false,
                shift: true,
            },
            None,
        ),
    ] {
        user.set_window_data(window, 0).unwrap();
        let input = Message::window(window, event, key, 0);
        assert_eq!(
            user.translate_accelerator(window, table, &input, modifiers),
            Ok(expected.is_some())
        );
        assert_eq!(user.window_data(window), Ok(expected.unwrap_or(0)));
        assert_eq!(input.id, event);
    }

    let key = Message::window(window, WM_SYSKEYDOWN, u32::from(b'Q'), 1 << 29);
    let control = KeyModifiers {
        control: true,
        shift: false,
    };
    assert_eq!(
        user.translate_accelerator(window, table, &key, control),
        Ok(false)
    );
    let key = Message { lparam: 0, ..key };
    assert_eq!(
        user.translate_accelerator(window, table, &key, control),
        Ok(true)
    );
    assert_eq!(user.window_data(window), Ok(3));
    let text = Message::window(window, WM_SYSCHAR, u32::from(b'c'), 0);
    assert_eq!(
        user.translate_accelerator(window, table, &text, no_modifiers),
        Ok(true)
    );
    assert_eq!(user.window_data(window), Ok(1));

    let mut duplicates = *MODULE;
    // The second entry normally binds 'q'; make it match the first entry.
    duplicates[0x132] = b'c';
    let resources = Resources::parse(&duplicates).unwrap();
    let table = load_accelerators(&resources, ResourceId::Number(1)).unwrap().unwrap();
    user.set_window_procedure(window, |user, message| {
        let window = message.window.unwrap();
        if message.id == WM_COMMAND {
            let commands = user.window_data(window).unwrap();
            user.set_window_data(window, (commands << 8) | message.wparam).unwrap();
            return 0;
        }
        user.def_window_proc(message)
    }).unwrap();
    user.set_window_data(window, 0).unwrap();
    assert_eq!(user.translate_accelerator(window, table, &text, no_modifiers), Ok(true));
    assert_eq!(user.window_data(window), Ok(0x0102));

    let mut broken = *MODULE;
    broken[315] &= !0x80;
    let resources = Resources::parse(&broken).unwrap();
    assert!(matches!(
        load_accelerators(&resources, ResourceId::Number(1)),
        Err(InvalidResource)
    ));
}

#[test]
fn rectangle_helpers_preserve_half_open_edges_and_checked_coordinates() {
    let mut rect = Rect::default();
    set_rect(&mut rect, 65536, -80000, 65540, -79000);
    assert!(pt_in_rect(rect, Point::new(65536, -79001)));
    assert!(!pt_in_rect(rect, Point::new(65540, -79001)));
    let mut copied = Rect::default();
    copy_rect(&mut copied, rect);
    offset_rect(&mut copied, -2, 5).unwrap();
    inflate_rect(&mut copied, -2, 5).unwrap();
    assert!(is_rect_empty(copied));
    assert!(!intersect_rect(&mut copied, rect, Rect::new(0, 0, 10, 10)));
    assert_eq!(copied, Rect::default());
    let empty = copied;
    assert!(union_rect(&mut copied, empty, rect));
    assert_eq!(copied, rect);
    assert_eq!(
        offset_rect(&mut copied, i32::MAX, 0),
        Err(Error::InvalidParameter)
    );
    assert_eq!(copied, rect);
    set_rect_empty(&mut copied);
    assert_eq!(copied, Rect::default());
}

#[test]
fn oem_byte_ranges_and_signed_extrema_use_32_bit_arguments() {
    use dcpu32_win_user::utilities::{fill_bytes, max_signed, min_signed, move_bytes};

    let mut memory = vec![0; 65_550];
    let start = 65_540;
    memory[start..start + 8].copy_from_slice(b"abcdefgh");
    move_bytes(&mut memory, start as u32, start as u32 + 2, 6).unwrap();
    assert_eq!(&memory[start..start + 8], b"ababcdef");
    move_bytes(&mut memory, start as u32 + 2, start as u32, 6).unwrap();
    assert_eq!(&memory[start..start + 8], b"abcdefef");
    assert_eq!(move_bytes(&mut memory, 0, u32::MAX, 2), Err(Error::InvalidParameter));
    assert_eq!(move_bytes(&mut memory, u32::MAX, 0, 0), Ok(()));
    let bytes = &mut memory[start..start + 8];
    assert_eq!(fill_bytes(bytes, 9, 0), Err(Error::InvalidParameter));
    assert_eq!(fill_bytes(bytes, 3, 0x1234_5678), Ok(0x1234_5678));
    assert_eq!(bytes, b"xxxdefef");
    assert_eq!(min_signed(-90_000, 70_000), -90_000);
    assert_eq!(max_signed(-90_000, 70_000), 70_000);
}
