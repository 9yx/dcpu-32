use dcpu32_gdi::{BrushHandle, ColorRef, DcHandle, DeviceProfile, Gdi};
use dcpu32_win_user::*;

fn screen<'a>(pixels: &'a mut [u32]) -> (Gdi<'a>, DcHandle) {
    let font = dcpu32_gdi::font::RasterFont::parse(include_bytes!(
        "../../gdi/tests/fixtures/probe.fnt"
    ))
    .unwrap();
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(400, 220, pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    (gdi, dc)
}

fn dispatch(
    user: &mut User,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    msg: Message,
) -> Result<(), Error> {
    if msg.id == WM_PAINT {
        user.paint(msg.window.unwrap(), gdi, dc, |_, _, _| Ok(()))?;
    } else {
        user.dispatch_message(msg)?;
    }
    Ok(())
}

fn owner(user: &mut User, procedure: WindowProc) -> WindowHandle {
    let class = user.register_class(b"Owner", Class { procedure }).unwrap();
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 120, 80),
        title: b"Owner",
        visible: true,
    })
    .unwrap()
}

#[test]
fn message_box_filter_has_its_own_context_code() {
    let mut user = User::new(400, 220);
    let mut pixels = vec![0; 400 * 220];
    let (mut gdi, dc) = screen(&mut pixels);
    user.set_windows_hook(WH_MSGFILTER, Some(|_, message, code| {
        if message.id == WM_KEYDOWN {
            assert_eq!((code, message.wparam), (MSGF_MESSAGEBOX, 0x58));
            message.wparam = 0x0d;
        }
        false
    })).unwrap();
    let mut sent = false;
    let result = user.message_box(
        MessageBoxSpec { owner: None, text: b"Test", caption: None, style: MB_OK },
        &mut gdi, dc,
        |user| {
            assert!(!sent);
            sent = true;
            user.post_key(0x58, true)?;
            Ok(true)
        },
        |user, gdi, message| dispatch(user, gdi, dc, message),
    ).unwrap();
    assert_eq!(result, Some(IDOK as i32));
}

#[test]
fn six_button_sets_return_the_focused_command_and_restore_the_owner() {
    let mut user = User::new(400, 220);
    let mut pixels = vec![0; 400 * 220];
    let (mut gdi, dc) = screen(&mut pixels);
    let owner = owner(&mut user, User::def_window_proc);
    for (style, ids, selected) in [
        (MB_OK, &[IDOK][..], IDOK),
        (MB_OKCANCEL | MB_DEFBUTTON2, &[IDOK, IDCANCEL][..], IDCANCEL),
        (
            MB_ABORTRETRYIGNORE | MB_DEFBUTTON3,
            &[IDABORT, IDRETRY, IDIGNORE][..],
            IDIGNORE,
        ),
        (
            MB_YESNOCANCEL | MB_DEFBUTTON2,
            &[IDYES, IDNO, IDCANCEL][..],
            IDNO,
        ),
        (MB_YESNO | MB_DEFBUTTON3, &[IDYES, IDNO][..], IDYES),
        (
            MB_RETRYCANCEL | MB_SYSTEMMODAL,
            &[IDRETRY, IDCANCEL][..],
            IDRETRY,
        ),
    ] {
        let result = user
            .message_box(
                MessageBoxSpec {
                    owner: Some(owner),
                    text: b"Test",
                    caption: None,
                    style,
                },
                &mut gdi,
                dc,
                |user| {
                    assert!(!user.is_window_enabled(owner));
                    let dialog = user.get_active_window().unwrap();
                    let system_modal = (style & MB_SYSTEMMODAL != 0).then_some(dialog);
                    assert_eq!(user.get_sys_modal_window(), system_modal);
                    assert_eq!(user.get_window_text(dialog), Ok(&b"Error!"[..]));
                    assert_eq!(user.get_window_owner(dialog), Ok(Some(owner)));
                    assert_eq!(user.children(dialog).count(), ids.len());
                    for &id in ids {
                        assert!(user.get_dlg_item(dialog, id)?.is_some());
                    }
                    assert_eq!(user.get_focus(), user.get_dlg_item(dialog, selected)?);
                    user.post_key(0x0d, true)?;
                    Ok(true)
                },
                |user, gdi, msg| dispatch(user, gdi, dc, msg),
            )
            .unwrap();
        assert_eq!(result, Some(selected as i32));
        assert_eq!(user.get_sys_modal_window(), None);
        assert!(user.is_window_enabled(owner));
        assert_eq!(user.get_focus(), Some(owner));
        assert_eq!(user.get_active_window(), Some(owner));
        assert_eq!(user.children(WindowHandle::DESKTOP).count(), 1);
    }
}

#[test]
fn escape_tab_and_mouse_follow_the_available_buttons() {
    let mut user = User::new(400, 220);
    let mut pixels = vec![0; 400 * 220];
    let (mut gdi, dc) = screen(&mut pixels);
    for (style, expected) in [(MB_YESNO, IDNO), (MB_OKCANCEL, IDCANCEL), (MB_YESNO, IDYES)] {
        let mut waiting = false;
        let result = user
            .message_box(
                MessageBoxSpec {
                    owner: None,
                    text: b"Confirm",
                    caption: Some(b"Prompt"),
                    style,
                },
                &mut gdi,
                dc,
                |user| {
                    assert!(!waiting);
                    waiting = true;
                    let dialog = user.get_active_window().unwrap();
                    assert_eq!(user.get_window_text(dialog), Ok(&b"Prompt"[..]));
                    if expected == IDYES {
                        let button = user.get_dlg_item(dialog, IDYES)?.unwrap();
                        let point = user.client_to_screen(button, Point::new(4, 4))?;
                        user.post_mouse(WM_LBUTTONDOWN, point, MK_LBUTTON)?;
                        user.post_mouse(WM_LBUTTONUP, point, 0)?;
                    } else {
                        user.post_key(0x1b, true)?;
                        if expected == IDNO {
                            user.post_key(0x09, true)?;
                            user.post_key(0x0d, true)?;
                        }
                    }
                    Ok(true)
                },
                |user, gdi, msg| dispatch(user, gdi, dc, msg),
            )
            .unwrap();
        assert_eq!(result, Some(expected as i32));
        assert_eq!(user.get_focus(), None);
    }
}

#[test]
fn message_box_paints_wrapped_text_and_asks_its_owner_for_a_brush() {
    let mut user = User::new(400, 220);
    let mut pixels = vec![0; 400 * 220];
    let (mut gdi, dc) = screen(&mut pixels);
    let owner = owner(&mut user, |user, msg| {
        if msg.id == WM_CTLCOLOR {
            let box_ = msg.source_window.unwrap();
            assert_eq!(msg.lparam, ControlColor::MessageBox as i32);
            assert_eq!(user.get_window_owner(box_), Ok(msg.window));
            return BrushHandle::GRAY.raw() as i32;
        }
        user.def_window_proc(msg)
    });
    let mut saw_box = false;
    let result = user
        .message_box(
            MessageBoxSpec {
                owner: Some(owner),
                text: b"AAAAAAAA AAAAAAAA AAAAAAAA AAAAAAAA AAAAAAAA AAAAAAAA AAAAAAAA AAAAAAAA AAAAAAAA",
                caption: Some(b"A"),
                style: MB_OK | MB_ICONHAND,
            },
            &mut gdi,
            dc,
            |user| {
                user.post_key(0x0d, true)?;
                Ok::<_, Error>(true)
            },
            |user, gdi, msg| {
                dispatch(user, gdi, dc, msg)?;
                let window = msg.window.unwrap();
                if msg.id == WM_PAINT && user.get_window_owner(window)? == Some(owner) {
                    saw_box = true;
                    let bounds = user.get_window_rect(window)?;
                    let border = Point::new(bounds.left, bounds.bottom - 3);
                    let inside = Point::new(bounds.left + 3, bounds.bottom - 3);
                    assert_eq!(gdi.get_pixel(dc, border), Ok(ColorRef::BLACK));
                    assert_eq!(gdi.get_pixel(dc, inside), Ok(ColorRef::rgb(128, 128, 128)));
                    let line_height = gdi.text_metrics(dc)?.height as i32;
                    let top = bounds.top + line_height + 14;
                    let hand = Point::new(bounds.left + 21, top + 8);
                    assert_eq!(gdi.get_pixel(dc, hand), Ok(ColorRef::BLACK));
                    let second_line = top + line_height;
                    assert!((second_line..second_line + line_height).any(|y| {
                        (bounds.left + 42..bounds.right - 10)
                            .any(|x| gdi.get_pixel(dc, Point::new(x, y)) == Ok(ColorRef::BLACK))
                    }));
                }
                Ok(())
            },
        )
        .unwrap();
    assert!(saw_box);
    assert_eq!(result, Some(IDOK as i32));
}

#[test]
fn failed_construction_releases_the_popup_and_its_partial_buttons() {
    let mut user = User::new(400, 220);
    let mut pixels = vec![0; 400 * 220];
    let (mut gdi, dc) = screen(&mut pixels);
    let owner = owner(&mut user, User::def_window_proc);
    for id in 0..(MAX_WINDOWS - 4) {
        user.create_button(ButtonSpec {
            parent: owner,
            rect: Rect::new(0, 0, 3, 3),
            text: b"",
            visible: true,
            id: id as u32,
            kind: ButtonKind::Push,
        })
        .unwrap();
    }
    let buttons = user.children(owner).count();
    let result = user.message_box::<Error>(
        MessageBoxSpec {
            owner: Some(owner),
            text: b"A",
            caption: None,
            style: MB_YESNOCANCEL,
        },
        &mut gdi,
        dc,
        |_| unreachable!(),
        |_, _, _| unreachable!(),
    );
    assert_eq!(result, Err(DialogBoxError::Window(Error::Capacity)));
    assert!(user.is_window_enabled(owner));
    assert_eq!(user.children(WindowHandle::DESKTOP).count(), 1);
    assert_eq!(user.children(owner).count(), buttons);
}
