use dcpu32_gdi::{font::RasterFont, ColorRef, Gdi};
use dcpu32_win_user::*;

const EDIT_ID: u32 = 0x1234_5678;

fn parent(user: &mut User, procedure: WindowProc) -> WindowHandle {
    let class = user.register_class(b"Parent", Class { procedure }).unwrap();
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 120, 60),
        title: b"Parent",
        visible: true,
    })
    .unwrap()
}

fn dispatch_next(user: &mut User, id: u32) {
    let msg = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(msg.id, id);
    user.dispatch_message(msg).unwrap();
}

#[test]
fn edit_class_text_selection_and_32_bit_parent_notifications() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, |user, msg| {
        if msg.id == WM_COMMAND {
            assert_eq!(msg.wparam, EDIT_ID);
            let sender = msg.source_window.unwrap();
            assert_eq!(user.get_parent(sender), Ok(msg.window));
            assert_eq!(user.get_class_name(sender), Ok(&b"EDIT"[..]));
            user.set_window_data(msg.window.unwrap(), msg.lparam as u32)
                .unwrap();
        }
        user.def_window_proc(msg)
    });
    assert_eq!(user.find_class(b"Edit"), Some(ClassHandle::EDIT));
    assert_eq!(
        user.register_class(
            b"EDIT",
            Class {
                procedure: User::def_window_proc
            }
        ),
        Err(Error::NameInUse)
    );
    let edit = user
        .create_edit(EditSpec {
            parent,
            rect: Rect::new(4, 4, 90, 25),
            text: b"demo",
            visible: true,
            id: EDIT_ID,
        })
        .unwrap();
    user.set_focus(Some(edit)).unwrap();
    assert_eq!(user.window_data(parent), Ok(EN_SETFOCUS as u32));
    assert_eq!(user.send_message(edit, WM_GETTEXTLENGTH, 0, 0), Ok(4));
    user.send_message(edit, EM_SETSEL, 0, 1 | (3 << 16))
        .unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((1, 3)));
    assert_eq!(user.send_message(edit, EM_GETSEL, 0, 0), Ok(1 | (3 << 16)));
    user.post_character('X').unwrap();
    dispatch_next(&mut user, WM_CHAR);
    assert_eq!(user.get_window_text(edit), Ok(&b"dXo"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((2, 2)));
    assert_eq!(user.window_data(parent), Ok(EN_CHANGE as u32));
    assert_eq!(user.send_message(edit, EM_GETMODIFY, 0, 0), Ok(1));

    user.send_message(edit, EM_LIMITTEXT, 3, 0).unwrap();
    user.post_character('!').unwrap();
    dispatch_next(&mut user, WM_CHAR);
    assert_eq!(user.get_window_text(edit), Ok(&b"dXo"[..]));
    user.post_key_with_modifiers(
        0x25,
        true,
        KeyModifiers {
            shift: true,
            control: false,
        },
    )
    .unwrap();
    dispatch_next(&mut user, WM_KEYDOWN);
    assert_eq!(user.get_edit_selection(edit), Ok((1, 2)));
    user.replace_edit_selection(edit, b"new").unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"dnewo"[..]));
    user.post_character('\u{8}').unwrap();
    dispatch_next(&mut user, WM_CHAR);
    user.post_key(0x2e, true).unwrap();
    dispatch_next(&mut user, WM_KEYDOWN);
    assert_eq!(user.get_window_text(edit), Ok(&b"dne"[..]));

    user.set_window_text(edit, b"longer than the typing limit")
        .unwrap();
    assert_eq!(user.get_window_text_length(edit), Ok(28));
    assert_eq!(user.send_message(edit, EM_GETMODIFY, 0, 0), Ok(0));
    user.set_focus(Some(parent)).unwrap();
    assert_eq!(user.window_data(parent), Ok(EN_KILLFOCUS as u32));
    user.destroy_window(parent).unwrap();
    assert!(!user.is_window(edit));
}

#[test]
fn edit_window_paints_selection_and_caret_through_the_window_dc() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user
        .create_window(WindowSpec {
            class: ClassHandle::EDIT,
            parent: Some(parent),
            rect: Rect::new(4, 4, 100, 40),
            title: b"AA",
            visible: true,
        })
        .unwrap();
    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi
        .create_raster_font(
            RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap(),
        )
        .unwrap();
    gdi.select_font(dc, font).unwrap();
    let cell = gdi.text_metrics(dc).unwrap().average_width as i32;
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(edit, gdi, dc, |_, _, _| unreachable!("EDIT owns its paint"))
            .unwrap();
    };
    user.set_focus(Some(edit)).unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), Some(Point::new(2, 2)));
    for (id, x) in [
        (WM_LBUTTONDOWN, 6),
        (WM_MOUSEMOVE, 6 + cell),
        (WM_LBUTTONUP, 6 + cell),
    ] {
        user.post_mouse(id, Point::new(x, 7), u32::from(id != WM_LBUTTONUP))
            .unwrap();
        dispatch_next(&mut user, id);
    }
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_edit_selection(edit), Ok((0, 1)));
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), None);
    assert_eq!(gdi.get_pixel(dc, Point::new(6, 6)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(7, 6)), Ok(ColorRef::BLACK));
    let background = ColorRef::rgb(10, 20, 30);
    let ink = ColorRef::rgb(40, 50, 60);
    user.set_sys_colors(&[(COLOR_WINDOW, background), (COLOR_WINDOWTEXT, ink)])
        .unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(6, 6)), Ok(background));
    assert_eq!(gdi.get_pixel(dc, Point::new(7, 6)), Ok(ink));
    user.set_sys_colors(&[
        (COLOR_WINDOW, ColorRef::WHITE),
        (COLOR_WINDOWTEXT, ColorRef::BLACK),
    ])
    .unwrap();
    user.set_focus(Some(parent)).unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(6, 6)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(7, 6)), Ok(ColorRef::WHITE));

    user.move_window(edit, Rect::new(4, 4, 9 + 2 * cell, 40))
        .unwrap();
    user.set_window_text(edit, b"AAAAAAAA").unwrap();
    user.set_focus(Some(edit)).unwrap();
    user.set_edit_selection(edit, 8, 8).unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), Some(Point::new(2 + 2 * cell, 2)));
    user.set_edit_selection(edit, 1, 8).unwrap();
    user.replace_edit_selection(edit, b"").unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), Some(Point::new(2 + cell, 2)));
}

#[test]
fn edit_releases_caret_and_capture_when_notification_destroys_it() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, |user, msg| {
        if msg.id == WM_COMMAND && msg.lparam == EN_CHANGE {
            user.destroy_window(msg.source_window.unwrap()).unwrap();
        }
        0
    });
    let edit = user
        .create_edit(EditSpec {
            parent,
            rect: Rect::new(4, 4, 100, 25),
            text: b"",
            visible: true,
            id: EDIT_ID,
        })
        .unwrap();
    user.set_focus(Some(edit)).unwrap();
    user.set_capture(edit).unwrap();
    user.create_caret(
        edit,
        CaretShape::Solid {
            width: 1,
            height: 12,
        },
        &Gdi::new(),
    )
    .unwrap();
    user.show_caret(Some(edit));
    user.post_character('X').unwrap();
    dispatch_next(&mut user, WM_CHAR);
    assert!(!user.is_window(edit));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_caret_pos(), None);
}
