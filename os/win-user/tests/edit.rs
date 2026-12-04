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
fn builtin_edit_keeps_its_full_initial_text_through_non_client_teardown() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let text = [b'x'; MAX_EDIT_BYTES];
    let edit = user.create_edit(EditSpec {
        parent,
        rect: Rect::new(4, 4, 90, 25),
        text: &text,
        visible: true,
        id: EDIT_ID,
    }).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&text[..]));
    user.set_window_procedure(edit, |user, message| {
        if message.id == WM_NCDESTROY {
            let edit = message.window.unwrap();
            assert_eq!(user.get_window_text(edit), Ok(&[b'x'; MAX_EDIT_BYTES][..]));
            let parent = user.get_parent(edit).unwrap().unwrap();
            user.set_window_data(parent, 1).unwrap();
        }
        user.def_window_proc(message)
    }).unwrap();
    user.destroy_window(edit).unwrap();
    assert_eq!(user.window_data(parent), Ok(1));
    assert!(!user.is_window(edit));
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
    assert_eq!(user.replace_edit_selection(edit, b"new"), Ok(false));
    assert_eq!(user.get_window_text(edit), Ok(&b"dXo"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 2)));
    user.send_message(edit, EM_LIMITTEXT, 5, 0).unwrap();
    assert_eq!(user.replace_edit_selection(edit, b"new\rignored"), Ok(true));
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
fn multiline_replacement_redraws_only_the_changed_rows() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT,
        parent: Some(parent),
        rect: Rect::new(4, 4, 110, 55),
        title: b"first\r\nsecond\r\nthird",
        visible: true,
    }, ES_MULTILINE).unwrap();
    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(RasterFont::parse(
        include_bytes!("../../gdi/tests/fixtures/probe.fnt"),
    ).unwrap()).unwrap();
    gdi.select_font(dc, font).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    user.set_focus(Some(edit)).unwrap();
    user.set_edit_selection(edit, 7, 13).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let marker = ColorRef::rgb(7, 61, 93);
    let outside = Point::new(90, 4 + 2 * height);
    let inside = Point::new(90, 4 + height);
    let background = gdi.get_pixel(dc, inside).unwrap();
    gdi.set_pixel(dc, outside, marker).unwrap();
    gdi.set_pixel(dc, inside, marker).unwrap();

    assert_eq!(user.replace_edit_selection(edit, b"replacement"), Ok(true));
    let dirty = user.get_update_rect(edit).unwrap().unwrap();
    assert_eq!((dirty.top, dirty.bottom), (height, 2 * height));
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, inside), Ok(background));
    assert_eq!(gdi.get_pixel(dc, outside), Ok(marker));

    let undo = Message::window(edit, EM_UNDO, 0, 0);
    assert_eq!(user.dispatch_message_on_display(undo, &mut gdi, dc), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"first\r\nsecond\r\nthird"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((7, 13)));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert_eq!(user.get_caret_pos(), None);
    assert_eq!(gdi.get_pixel(dc, outside), Ok(marker));

    let type_char = Message::window(edit, WM_CHAR, b'X' as u32, 0);
    assert_eq!(user.dispatch_message_on_display(type_char, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_window_text(edit), Ok(&b"first\r\nX\r\nthird"[..]));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert_eq!(user.get_caret_pos().unwrap().y, height);
    assert_eq!(gdi.get_pixel(dc, outside), Ok(marker));

    let first_row = Point::new(90, 4);
    gdi.set_pixel(dc, first_row, marker).unwrap();
    let mut font = *include_bytes!("../../gdi/tests/fixtures/probe.fnt");
    font[78..80].copy_from_slice(&3_u16.to_le_bytes());
    let font = gdi.create_raster_font(RasterFont::parse(&font).unwrap()).unwrap();
    gdi.select_font(dc, font).unwrap();
    assert_eq!(user.dispatch_message_on_display(type_char, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert_eq!(user.get_caret_pos().unwrap().y, height + 3);
    assert_eq!(gdi.get_pixel(dc, first_row), Ok(background));

    let cell = gdi.text_metrics(dc).unwrap().average_width as i32;
    user.move_window(edit, Rect::new(4, 4, 4 + 4 * cell, 55)).unwrap();
    user.set_window_text(edit, b"AA BBB").unwrap();
    user.set_edit_selection(edit, 3, 6).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(2));
    let second_row = Point::new(4 + 3 * cell, 4 + height + 3);
    gdi.set_pixel(dc, second_row, marker).unwrap();
    user.send_message(edit, WM_SETREDRAW, 0, 0).unwrap();
    assert_eq!(user.replace_edit_selection_on_display(edit, b"B", &mut gdi, dc), Ok(true));
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(1));
    let dirty = user.get_update_rect(edit).unwrap().unwrap();
    assert_eq!((dirty.top, dirty.bottom), (0, 2 * (height + 3)));
    assert_eq!(gdi.get_pixel(dc, second_row), Ok(marker));
    user.send_message(edit, WM_SETREDRAW, 1, 0).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, second_row), Ok(background));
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
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, 0)));
    assert_eq!(user.get_edit_rect(edit), Ok(Rect::new(0, 0, (96 / cell) * cell + 1, gdi.text_metrics(dc).unwrap().height as i32)));
    let midpoint = 4 + (cell + 1) / 2;
    for (id, x, selection) in [
        (WM_LBUTTONDOWN, midpoint - 1, (0, 0)),
        (WM_MOUSEMOVE, midpoint, (0, 1)),
        (WM_LBUTTONUP, 4 + cell * 2, (0, 1)),
    ] {
        user.post_mouse(id, Point::new(x, 7), u32::from(id != WM_LBUTTONUP))
            .unwrap();
        dispatch_next(&mut user, id);
        assert_eq!(user.get_edit_selection(edit), Ok(selection));
    }
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_edit_selection(edit), Ok((0, 1)));
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), None);
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::BLACK));
    user.send_message(edit, WM_SETREDRAW, 0, 0).unwrap();
    assert!(user.is_window_visible(edit));
    assert_eq!(user.get_focus(), Some(edit));
    user.set_edit_selection(edit, 1, 1).unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::WHITE));
    assert!(user.peek_message(MessageFilter { window: Some(edit), range: Some((WM_PAINT, WM_PAINT)) }, false).is_none());
    user.send_message(edit, WM_SETREDRAW, 1, 0).unwrap();
    assert!(user.peek_message(MessageFilter { window: Some(edit), range: Some((WM_PAINT, WM_PAINT)) }, false).is_some());
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::BLACK));
    let background = ColorRef::rgb(10, 20, 30);
    let ink = ColorRef::rgb(40, 50, 60);
    user.set_sys_colors(&[(COLOR_WINDOW, background), (COLOR_WINDOWTEXT, ink)])
        .unwrap();
    let select = Message::window(edit, EM_SETSEL, 0, 1 << 16);
    assert_eq!(user.dispatch_message_on_display(select, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert!(user.take_display_redraw());
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::from_raw(!ink.raw())));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::from_raw(!background.raw())));
    assert_eq!(gdi.get_pixel(dc, Point::new(4 + cell, 4)), Ok(ink));
    let unchanged = Point::new(4, 4);
    let changed = Point::new(4 + cell, 4);
    let marker = ColorRef::rgb(7, 61, 93);
    gdi.set_pixel(dc, unchanged, marker).unwrap();
    let extend = Message::window(edit, EM_SETSEL, 0, 2 << 16);
    assert_eq!(user.dispatch_message_on_display(extend, &mut gdi, dc), Ok(0));
    assert_eq!(gdi.get_pixel(dc, unchanged), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, changed), Ok(ColorRef::from_raw(!ink.raw())));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert_eq!(user.dispatch_message_on_display(select, &mut gdi, dc), Ok(0));
    assert_eq!(gdi.get_pixel(dc, changed), Ok(ink));
    user.invalidate_rect(edit, Some(Rect::new(0, 0, 1, 1)), true).unwrap();
    assert_eq!(user.dispatch_message_on_display(extend, &mut gdi, dc), Ok(0));
    assert_eq!(gdi.get_pixel(dc, unchanged), Ok(ColorRef::from_raw(!ink.raw())));
    assert_eq!(user.dispatch_message_on_display(select, &mut gdi, dc), Ok(0));
    let outside = Point::new(5 + cell, 4);
    gdi.set_pixel(dc, outside, marker).unwrap();
    let collapse = Message::window(edit, EM_SETSEL, 0, 1 | (1 << 16));
    assert_eq!(user.dispatch_message_on_display(collapse, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_caret_pos(), Some(Point::new(cell, 0)));
    assert_eq!(gdi.get_pixel(dc, outside), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, changed), Ok(ColorRef::from_raw(!ink.raw())));
    let move_caret = Message::window(edit, EM_SETSEL, 0, 2 | (2 << 16));
    assert_eq!(user.dispatch_message_on_display(move_caret, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_caret_pos(), Some(Point::new(2 * cell, 0)));
    assert_eq!(gdi.get_pixel(dc, changed), Ok(ink));
    assert_eq!(user.dispatch_message_on_display(select, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_caret_pos(), None);
    assert_eq!(gdi.get_pixel(dc, outside), Ok(marker));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    let mut right = Message::window(edit, WM_KEYDOWN, 0x27, 0);
    right.modifiers.shift = true;
    assert_eq!(user.dispatch_message_on_display(right, &mut gdi, dc), Ok(0));
    assert_eq!(user.get_edit_selection(edit), Ok((0, 2)));
    assert_eq!(gdi.get_pixel(dc, unchanged), Ok(ColorRef::from_raw(!ink.raw())));
    assert_eq!(gdi.get_pixel(dc, changed), Ok(ColorRef::from_raw(!ink.raw())));
    assert_eq!(user.get_update_rect(edit), Ok(None));

    let marker_point = Point::new(4 + 3 * cell, 4);
    gdi.set_pixel(dc, marker_point, marker).unwrap();
    for (id, x, selection) in [
        (WM_LBUTTONDOWN, cell, (1, 1)),
        (WM_MOUSEMOVE, 2 * cell, (1, 2)),
        (WM_LBUTTONUP, 2 * cell, (1, 2)),
    ] {
        let mut mouse = Message::window(edit, id, u32::from(id != WM_LBUTTONUP), 0);
        mouse.client_point = Point::new(x, 0);
        assert_eq!(user.dispatch_message_on_display(mouse, &mut gdi, dc), Ok(0));
        assert_eq!(user.get_edit_selection(edit), Ok(selection));
        assert_eq!(user.get_update_rect(edit), Ok(None));
        assert_eq!(gdi.get_pixel(dc, marker_point), Ok(marker));
    }
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_caret_pos(), None);
    assert_eq!(gdi.get_pixel(dc, unchanged), Ok(ink));
    assert_eq!(gdi.get_pixel(dc, changed), Ok(ColorRef::from_raw(!ink.raw())));
    assert_eq!(user.dispatch_message_on_display(select, &mut gdi, dc), Ok(0));
    user.set_sys_colors(&[
        (COLOR_WINDOW, ColorRef::WHITE),
        (COLOR_WINDOWTEXT, ColorRef::BLACK),
    ])
    .unwrap();
    user.set_focus(Some(parent)).unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::WHITE));

    let style = user.get_window_long(edit, GWL_STYLE).unwrap();
    assert_eq!(user.set_window_long(edit, GWL_STYLE, style | ES_NOHIDESEL), Ok(style));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::BLACK));
    assert_eq!(user.get_focus(), Some(parent));
    assert_eq!(user.get_caret_pos(), None);
    assert_eq!(user.set_window_word(edit, GWL_STYLE, style), Ok(style | ES_NOHIDESEL));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::BLACK));
    assert_eq!(user.get_edit_selection(edit), Ok((0, 1)));

    user.move_window(edit, Rect::new(4, 4, 4 + 2 * cell, 40))
        .unwrap();
    user.set_window_text(edit, b"AAAAAAAA").unwrap();
    user.set_focus(Some(edit)).unwrap();
    user.set_edit_selection(edit, 8, 8).unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), Some(Point::new(2 * cell, 0)));
    user.set_edit_selection(edit, 1, 8).unwrap();
    user.replace_edit_selection(edit, b"").unwrap();
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), Some(Point::new(cell, 0)));
}

#[test]
fn edit_releases_caret_and_capture_when_notification_destroys_it() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, |user, msg| {
        if msg.id == WM_COMMAND && msg.lparam == EN_CHANGE {
            user.destroy_window(msg.source_window.unwrap()).unwrap();
            return 0;
        }
        user.def_window_proc(msg)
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

#[test]
fn multiline_edit_counts_hard_breaks_and_places_the_caret_on_the_clicked_line() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 100, 60),
        title: b"a\r\nbc\r\n", visible: true,
    }, ES_MULTILINE).unwrap();
    assert_ne!(user.get_window_long(edit, GWL_STYLE).unwrap() & ES_MULTILINE, 0);
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(3));
    for (row, index) in [(0, 0), (1, 3), (2, 7), (3, -1)] {
        assert_eq!(user.send_message(edit, EM_LINEINDEX, row, 0), Ok(index));
    }
    user.post_mouse(WM_LBUTTONDOWN, Point::new(9, 17), 1).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    assert_eq!(user.get_edit_selection(edit), Ok((4, 4)));
    assert_eq!(user.send_message(edit, EM_LINEINDEX, u32::MAX, 0), Ok(3));
    user.send_message(edit, WM_CHAR, 13, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"a\r\nb\r\nc\r\n"[..]));
    user.send_message(edit, WM_CHAR, 8, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"a\r\nbc\r\n"[..]));
    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(
        RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap(),
    ).unwrap();
    gdi.select_font(dc, font).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::new(metrics.average_width as i32, metrics.height as i32)));
    user.set_window_text(edit, b"AA\r\nAA").unwrap();
    user.set_edit_selection(edit, 1, 5).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let cell = metrics.average_width as i32;
    let height = metrics.height as i32;
    assert_eq!(gdi.get_pixel(dc, Point::new(cell + 1, 0)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(1, height)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(cell + 1, height)), Ok(ColorRef::WHITE));
}

#[test]
fn multiline_edit_alignment_shares_oem_row_origin_for_paint_caret_and_mouse() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(
        RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap(),
    ).unwrap();
    gdi.select_font(dc, font).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    let cell = metrics.average_width as i32;
    let line_height = metrics.height as i32;

    for (alignment, divisor) in [(ES_CENTER, 2), (ES_RIGHT, 1)] {
        let edit = user.create_window_with_styles(WindowSpec {
            class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 52),
            title: b"AA\r\nA", visible: true,
        }, ES_MULTILINE | alignment).unwrap();
        assert_eq!(user.get_window_long(edit, GWL_STYLE).unwrap() & (ES_CENTER | ES_RIGHT), alignment);
        user.set_focus(Some(edit)).unwrap();
        user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
        let rect = user.get_edit_rect(edit).unwrap();
        let first = rect.left + (rect.right - rect.left - 4 * cell) / divisor;
        let last = rect.left + (rect.right - rect.left - 2 * cell) / divisor;
        assert_eq!(user.get_caret_pos(), Some(Point::new(first, 0)));
        assert_eq!(gdi.get_pixel(dc, Point::new(rect.left + 1, 0)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(first + cell, 0)), Ok(ColorRef::BLACK));
        assert_eq!(gdi.get_pixel(dc, Point::new(last, line_height)), Ok(ColorRef::BLACK));

        for id in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
            user.post_mouse(id, Point::new(last + cell, line_height + 1), u32::from(id == WM_LBUTTONDOWN)).unwrap();
            dispatch_next(&mut user, id);
        }
        assert_eq!(user.get_edit_selection(edit), Ok((5, 5)));
        user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
        assert_eq!(user.get_caret_pos(), Some(Point::new(last + cell, line_height)));
        let scroll = Message::window(edit, WM_HSCROLL, SB_LINEDOWN, 0);
        assert_eq!(user.dispatch_message_on_display(scroll, &mut gdi, dc), Ok(0x10001));
        assert_eq!(user.get_caret_pos(), Some(Point::new(last + cell, line_height)));
        assert_eq!(gdi.get_pixel(dc, Point::new(last, line_height)), Ok(ColorRef::BLACK));

        user.set_edit_selection(edit, 0, 1).unwrap();
        user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(first + 1, 0)), Ok(ColorRef::BLACK));
        assert_eq!(gdi.get_pixel(dc, Point::new(first + cell + 1, 0)), Ok(ColorRef::WHITE));
        user.destroy_window(edit).unwrap();
    }
}

#[test]
fn multiline_edit_uses_external_leading_for_text_and_caret() {
    let mut font = *include_bytes!("../../gdi/tests/fixtures/probe.fnt");
    font[78..80].copy_from_slice(&3_u16.to_le_bytes());
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 52),
        title: b"A\r\nA", visible: true,
    }, ES_MULTILINE).unwrap();
    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(RasterFont::parse(&font).unwrap()).unwrap();
    gdi.select_font(dc, font).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    assert_eq!(metrics.external_leading, 3);
    user.set_focus(Some(edit)).unwrap();
    user.set_edit_selection(edit, 3, 3).unwrap();
    assert_eq!(user.send_message(edit, EM_SETFONT, 10, 0), Ok(0));
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let height = (metrics.height + metrics.external_leading) as i32;
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, height)));
    assert_eq!(gdi.selected_font_handle(dc), Ok(Some(font)));
    user.post_mouse(WM_LBUTTONDOWN, Point::new(0, height - 1), MK_LBUTTON).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    assert_eq!(user.get_edit_selection(edit), Ok((0, 0)));
    user.post_mouse(WM_LBUTTONUP, Point::new(0, height - 1), 0).unwrap();
    dispatch_next(&mut user, WM_LBUTTONUP);
    user.post_mouse(WM_LBUTTONDOWN, Point::new(0, height), MK_LBUTTON).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    assert_eq!(user.get_edit_selection(edit), Ok((3, 3)));

    user.send_message(edit, EM_SETFONT, 13, 0).unwrap();
    let formatting = Rect::new(2, 3, 30, 50);
    user.set_edit_rect(edit, formatting, false).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_edit_rect(edit), Ok(formatting));

    user.send_message(edit, EM_SETFONT, 10, 0).unwrap();
    user.move_window(edit, Rect::new(0, 0, 40, 45)).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let cell = metrics.average_width as i32;
    assert_eq!(user.get_edit_rect(edit), Ok(Rect::new(0, 0, 40 / cell * cell + 1, 45)));
}

#[test]
fn multiline_edit_format_rect_changes_drawing_and_keeps_size_metrics_until_resize() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 52),
        title: b"ABCDEFGHIJKL", visible: true,
    }, ES_MULTILINE).unwrap();
    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(
        RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap(),
    ).unwrap();
    gdi.select_font(dc, font).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    let cell = metrics.average_width as i32;
    user.set_focus(Some(edit)).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    let old_count = user.send_message(edit, EM_GETLINECOUNT, 0, 0).unwrap();
    let old_line = user.send_message(edit, EM_LINEINDEX, 1, 0).unwrap();
    assert_eq!(user.get_update_rect(edit), Ok(None));

    let custom = Rect::new(5, 6, 5 + 2 * cell, 40);
    user.set_edit_rect(edit, custom, false).unwrap();
    assert_eq!(user.get_edit_rect(edit), Ok(custom));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(old_count));
    assert_eq!(user.send_message(edit, EM_LINEINDEX, 1, 0), Ok(old_line));
    user.set_edit_rect(edit, custom, true).unwrap();
    assert!(user.get_update_rect(edit).unwrap().is_some());
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::new(custom.left, custom.top)));

    user.move_window(edit, Rect::new(0, 0, 2 * cell, 52)).unwrap();
    assert_eq!(user.get_edit_rect(edit), Ok(Rect::new(0, 0, 2 * cell + 1, 52)));
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(6));
    assert_eq!(user.send_message(edit, EM_LINEINDEX, 1, 0), Ok(2));
    let page_step = (52 / metrics.height as i32 - 1).min(4);
    assert!(page_step > 0);
    user.set_edit_rect(edit, Rect::new(5, 6, 5 + 2 * cell, 7), false).unwrap();
    assert_eq!(user.send_message(edit, WM_VSCROLL, SB_PAGEDOWN, 0), Ok(0x10000 | page_step));
    user.show_window(edit, false).unwrap();
    user.set_edit_rect(edit, custom, false).unwrap();
    assert!(!user.is_window_visible(edit));
    user.set_edit_rect(edit, custom, true).unwrap();
    assert!(user.is_window_visible(edit));

    let single = user.create_edit(EditSpec {
        parent, rect: Rect::new(0, 0, 40, 20), text: b"x", visible: true, id: EDIT_ID,
    }).unwrap();
    assert_eq!(user.set_edit_rect(single, custom, true), Err(Error::InvalidParameter));
}

#[test]
fn multiline_edit_tab_expands_from_the_display_row_and_undoes_as_one_edit() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 45),
        title: b"12345\r\nabZ", visible: true,
    }, ES_MULTILINE).unwrap();
    user.set_focus(Some(edit)).unwrap();
    user.set_edit_selection(edit, 9, 10).unwrap();
    let key = Message::window(edit, WM_KEYDOWN, 9, 0);
    assert_eq!(user.translate_message(&key, |_, _| Some('\t')), Ok(true));
    let filter = MessageFilter { window: Some(edit), range: Some((WM_CHAR, WM_CHAR)) };
    let character = user.peek_message(filter, true).unwrap();
    user.dispatch_message(character).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"12345\r\nab      "[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((15, 15)));
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"12345\r\nabZ"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((9, 10)));

    user.move_window(edit, Rect::new(0, 0, 32, 45)).unwrap();
    user.set_window_text(edit, b"ABC DEF").unwrap();
    user.set_edit_selection(edit, 5, 5).unwrap();
    user.send_message(edit, WM_CHAR, 9, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"ABC D       EF"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((12, 12)));

    user.set_window_text(edit, b"12345678").unwrap();
    user.move_window(edit, Rect::new(0, 0, 144, 45)).unwrap();
    user.set_edit_selection(edit, 8, 8).unwrap();
    user.send_message(edit, WM_CHAR, 9, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"12345678        "[..]));
    user.send_message(edit, EM_LIMITTEXT, 16, 0).unwrap();
    user.send_message(edit, WM_CHAR, 9, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"12345678        "[..]));

    let single = user.create_edit(EditSpec {
        parent, rect: Rect::new(0, 0, 80, 25), text: b"x", visible: true, id: EDIT_ID,
    }).unwrap();
    user.send_message(single, WM_CHAR, 9, 0).unwrap();
    assert_eq!(user.get_window_text(single), Ok(&b"x"[..]));
}

#[test]
fn multiline_edit_treats_materialized_soft_break_as_one_character() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 32, 45),
        title: b"ABC DEF", visible: true,
    }, ES_MULTILINE).unwrap();
    assert_eq!(user.send_message(edit, EM_FMTLINES, 1, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"ABC \r\r\nDEF"[..]));
    user.set_edit_selection(edit, 4, 4).unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x27, 0).unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((7, 7)));
    user.send_message(edit, WM_KEYDOWN, 0x25, 0).unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((4, 4)));
    user.send_message(edit, WM_KEYDOWN, 0x2e, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"ABC DEF"[..]));
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    user.set_edit_selection(edit, 7, 7).unwrap();
    user.send_message(edit, WM_CHAR, 8, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"ABC DEF"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((4, 4)));
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"ABC \r\r\nDEF"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((4, 7)));
}

#[test]
fn multiline_edit_undo_restores_the_replaced_range_and_records_its_inverse() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 40, 45),
        title: b"abcd\r\nxy", visible: true,
    }, ES_MULTILINE).unwrap();
    assert_eq!(user.send_message(edit, EM_CANUNDO, 0, 0), Ok(0));
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(0));
    user.set_edit_selection(edit, 1, 6).unwrap();
    assert_eq!(user.replace_edit_selection(edit, b"Q"), Ok(true));
    assert_eq!(user.get_window_text(edit), Ok(&b"aQxy"[..]));
    assert_eq!(user.send_message(edit, EM_CANUNDO, 0, 0), Ok(1));
    user.set_edit_selection(edit, 0, 0).unwrap();
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"abcd\r\nxy"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 6)));
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(2));
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"aQxy"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 2)));
    assert_eq!(user.send_message(edit, EM_GETMODIFY, 0, 0), Ok(1));

    user.set_window_text(edit, b"abcd").unwrap();
    assert_eq!(user.send_message(edit, EM_CANUNDO, 0, 0), Ok(0));
    user.set_edit_selection(edit, 1, 3).unwrap();
    user.send_message(edit, WM_CLEAR, 0, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"ad"[..]));
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"abcd"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 3)));
    user.set_edit_selection(edit, 4, 4).unwrap();
    user.send_message(edit, WM_CHAR, b'e'.into(), 0).unwrap();
    user.send_message(edit, WM_CHAR, b'f'.into(), 0).unwrap();
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"abcde"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((5, 5)));
    user.send_message(edit, WM_CHAR, 8, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"abcd"[..]));
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&b"abcde"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((4, 5)));

    user.set_edit_selection(edit, 0, 0).unwrap();
    user.send_message(edit, WM_CHAR, 8, 0).unwrap();
    assert_eq!(user.send_message(edit, EM_CANUNDO, 0, 0), Ok(0));

    let full = [b'X'; MAX_EDIT_BYTES];
    user.set_window_text(edit, &full).unwrap();
    user.set_edit_selection(edit, 0, 1).unwrap();
    assert_eq!(user.replace_edit_selection(edit, b"Y"), Ok(true));
    assert_eq!(user.replace_edit_selection(edit, b"Z"), Err(Error::Capacity));
    assert_eq!(user.send_message(edit, EM_UNDO, 0, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&full[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((0, 1)));
}

#[test]
fn multiline_edit_formats_soft_breaks_in_the_text_buffer() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let raw = b"ab cdxyz\r\nzz";
    let spec = WindowSpec {
        class: ClassHandle::EDIT,
        parent: Some(parent),
        rect: Rect::new(0, 0, 40, 45),
        title: raw,
        visible: true,
    };
    let edit = user.create_window_with_styles(spec, ES_MULTILINE).unwrap();
    user.set_edit_selection(edit, 1, 3).unwrap();
    assert_eq!(user.send_message(edit, EM_FMTLINES, 1, 0), Ok(1));
    let formatted = b"ab \r\r\ncdxyz\r\nzz";
    assert_eq!(user.get_window_text(edit), Ok(&formatted[..]));
    assert_eq!(user.get_window_text_length(edit), Ok(formatted.len() as u32));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 3)));
    assert_eq!(user.send_message(edit, EM_GETMODIFY, 0, 0), Ok(0));
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(3));
    assert_eq!(user.send_message(edit, EM_LINEINDEX, 1, 0), Ok(6));
    let mut line = [0; 8];
    assert_eq!(user.get_edit_line(edit, 0, &mut line), Ok(3));
    assert_eq!(&line[..3], b"ab ");
    assert_eq!(user.send_message(edit, EM_FMTLINES, 1, 0), Ok(1));
    assert_eq!(user.get_window_text(edit), Ok(&formatted[..]));
    assert_eq!(user.send_message(edit, EM_FMTLINES, 0, 0), Ok(0));
    assert_eq!(user.get_window_text(edit), Ok(&raw[..]));
    assert_eq!(user.send_message(edit, EM_LINEINDEX, 1, 0), Ok(3));
    user.set_window_text(edit, formatted).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&raw[..]));

    let unwrapped = user.create_window_with_styles(spec, ES_MULTILINE | ES_AUTOHSCROLL).unwrap();
    assert_eq!(user.send_message(unwrapped, EM_FMTLINES, 1, 0), Ok(0));
    assert_eq!(user.get_window_text(unwrapped), Ok(&raw[..]));
    user.set_window_text(edit, b"one").unwrap();
    assert_eq!(user.send_message(edit, EM_FMTLINES, 1, 0), Ok(0));

    let full = [b'X'; MAX_EDIT_BYTES];
    user.set_window_text(edit, &full).unwrap();
    user.set_edit_selection(edit, 3, 5).unwrap();
    assert_eq!(user.send_message(edit, EM_FMTLINES, 1, 0), Ok(0));
    assert_eq!(user.get_window_text(edit), Ok(&full[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((3, 5)));
}

#[test]
fn multiline_edit_wraps_words_and_reflows_line_queries_without_changing_text() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let text = b"ab cdxyz\r\nzz";
    let spec = WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 40, 45),
        title: text, visible: true,
    };
    let edit = user.create_window_with_styles(spec, ES_MULTILINE).unwrap();
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(3));
    for (row, start, bytes) in [(0, 0, &b"ab "[..]), (1, 3, &b"cdxyz"[..]), (2, 10, &b"zz"[..])] {
        let mut line = [0; 8];
        assert_eq!(user.send_message(edit, EM_LINEINDEX, row, 0), Ok(start));
        assert_eq!(user.send_message(edit, EM_LINELENGTH, start as u32, 0), Ok(bytes.len() as i32));
        assert_eq!(user.get_edit_line(edit, row, &mut line), Ok(bytes.len()));
        assert_eq!(&line[..bytes.len()], bytes);
    }
    user.set_focus(Some(edit)).unwrap();
    user.set_edit_selection(edit, 1, 1).unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x28, 0).unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((4, 4)));
    user.post_mouse(WM_LBUTTONDOWN, Point::new(8, 16), MK_LBUTTON).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    assert_eq!(user.get_edit_selection(edit), Ok((4, 4)));
    user.post_mouse(WM_LBUTTONUP, Point::new(8, 16), 0).unwrap();
    dispatch_next(&mut user, WM_LBUTTONUP);

    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(
        RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap(),
    ).unwrap();
    gdi.select_font(dc, font).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    let cell = metrics.average_width as i32;
    let height = metrics.height as i32;
    user.move_window(edit, Rect::new(0, 0, 5 * cell, 45)).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();

    user.send_message(edit, WM_KEYDOWN, 0x24, 0).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((3, 3)));
    assert_eq!(user.send_message(edit, EM_LINEINDEX, u32::MAX, 0), Ok(3));
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, height)));

    user.set_window_text(edit, b"A       B").unwrap();
    user.set_edit_selection(edit, 6, 6).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.send_message(edit, EM_LINEINDEX, 1, 0), Ok(8));
    assert_eq!(user.send_message(edit, EM_LINEINDEX, u32::MAX, 0), Ok(0));
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, height)));
    user.set_window_text(edit, text).unwrap();

    user.move_window(edit, Rect::new(0, 0, 10 * cell, 45)).unwrap();
    assert_eq!(user.send_message(edit, EM_GETLINECOUNT, 0, 0), Ok(2));
    assert_eq!(user.send_message(edit, EM_LINEINDEX, 1, 0), Ok(10));
    assert_eq!(user.get_window_text(edit), Ok(&text[..]));
    let unwrapped = user.create_window_with_styles(spec, ES_MULTILINE | ES_AUTOHSCROLL).unwrap();
    assert_eq!(user.send_message(unwrapped, EM_GETLINECOUNT, 0, 0), Ok(2));

    user.move_window(edit, Rect::new(0, 0, 3 * cell, 45)).unwrap();
    user.set_window_text(edit, b"abcdef").unwrap();
    assert_eq!(user.send_message(edit, EM_LINEINDEX, 1, 0), Ok(3));
    user.set_oem_lead_bytes(OemLeadBytes::new([0x81, 0x9f], [0xe0, 0xfc]));
    user.set_window_text(edit, b"xA\x81\x82Z").unwrap();
    assert_eq!(user.send_message(edit, EM_LINEINDEX, 1, 0), Ok(2));
    let mut line = [0; 8];
    assert_eq!(user.get_edit_line(edit, 1, &mut line), Ok(3));
    assert_eq!(&line[..3], b"\x81\x82Z");
}

#[test]
fn multiline_navigation_and_delete_use_line_boundaries() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 100, 60),
        title: b"abcd\r\nxy\r\nz", visible: true,
    }, ES_MULTILINE).unwrap();
    user.set_focus(Some(edit)).unwrap();
    user.set_edit_selection(edit, 3, 3).unwrap();
    for (key, expected) in [(0x28, 8), (0x24, 6), (0x25, 4), (0x27, 6), (0x23, 8), (0x26, 2)] {
        user.send_message(edit, WM_KEYDOWN, key, 0).unwrap();
        assert_eq!(user.get_edit_selection(edit), Ok((expected, expected)));
    }
    for (key, expected) in [(0x23, 11), (0x24, 0)] {
        user.post_key_with_modifiers(key, true, KeyModifiers { shift: false, control: true }).unwrap();
        dispatch_next(&mut user, WM_KEYDOWN);
        assert_eq!(user.get_edit_selection(edit), Ok((expected, expected)));
    }
    user.set_edit_selection(edit, 4, 4).unwrap();
    user.post_key_with_modifiers(0x27, true, KeyModifiers { shift: true, control: false }).unwrap();
    dispatch_next(&mut user, WM_KEYDOWN);
    assert_eq!(user.get_edit_selection(edit), Ok((4, 6)));
    user.send_message(edit, WM_KEYDOWN, 0x2e, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"abcdxy\r\nz"[..]));
    user.set_edit_selection(edit, 6, 6).unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x2e, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"abcdxyz"[..]));
}

#[test]
fn clear_removes_the_selection_and_sets_the_oem_modified_flag_even_at_a_caret() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    for styles in [0, ES_MULTILINE] {
        let text: &[u8] = if styles == 0 { b"abcd" } else { b"a\r\nd" };
        let edit = user.create_window_with_styles(WindowSpec {
            class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 48),
            title: text, visible: true,
        }, styles).unwrap();
        user.set_edit_selection(edit, 3, 1).unwrap();
        user.send_message(edit, WM_CLEAR, 0, 0).unwrap();
        assert_eq!(user.get_window_text(edit), Ok(&b"ad"[..]));
        assert_eq!(user.get_edit_selection(edit), Ok((1, 1)));
        assert_eq!(user.send_message(edit, EM_GETMODIFY, 0, 0), Ok(1));
        user.send_message(edit, EM_SETMODIFY, 0, 0).unwrap();
        user.send_message(edit, WM_CLEAR, 0, 0).unwrap();
        assert_eq!(user.get_window_text(edit), Ok(&b"ad"[..]));
        assert_eq!(user.send_message(edit, EM_GETMODIFY, 0, 0), Ok(1));
    }
}

#[test]
fn edit_clipboard_uses_ansi_text_and_only_deletes_after_a_successful_copy() {
    use core::sync::atomic::{AtomicUsize, Ordering};

    static BEEPS: AtomicUsize = AtomicUsize::new(0);
    static COPIES: AtomicUsize = AtomicUsize::new(0);
    let clipboard = EditClipboard {
        write: |user, window, text| {
            let state = user.window_data(window)?;
            assert_eq!(text, if state == 3 { &b"\0"[..] } else { &b"bc\0"[..] });
            match state {
                1 => Err(Error::Unsupported),
                2 => user.set_window_text(window, b"changed during copy"),
                _ => {
                    COPIES.fetch_add(1, Ordering::Relaxed);
                    Ok(())
                }
            }
        },
        read: |_, _, out| {
            let text = b"XY\r\nZ\0";
            out[..text.len()].copy_from_slice(text);
            Ok(text.len())
        },
    };
    let mut user = User::new(120, 60).with_edit_clipboard(clipboard).with_message_beep(|kind| {
        assert_eq!(kind, 0);
        BEEPS.fetch_add(1, Ordering::Relaxed);
    });
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_edit(EditSpec {
        parent, rect: Rect::new(0, 0, 80, 48), text: b"abcd", visible: true, id: 7,
    }).unwrap();
    user.set_edit_selection(edit, 3, 1).unwrap();
    user.send_message(edit, WM_COPY, 0, 0).unwrap();
    assert_eq!(user.send_message(edit, EM_GETMODIFY, 0, 0), Ok(0));
    user.set_window_data(edit, 1).unwrap();
    user.send_message(edit, WM_CUT, 0, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"abcd"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 3)));
    user.set_window_data(edit, 2).unwrap();
    user.send_message(edit, WM_CUT, 0, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"changed during copy"[..]));
    user.set_window_data(edit, 0).unwrap();
    for (key, shift, copies) in [(0x2e, false, 2), (0x2e, true, 2), (0x0c, false, 2)] {
        user.set_window_text(edit, b"abcd").unwrap();
        user.set_edit_selection(edit, 1, 3).unwrap();
        let mut message = Message::window(edit, WM_KEYDOWN, key, 0);
        message.modifiers.shift = shift;
        user.dispatch_message(message).unwrap();
        assert_eq!(user.get_window_text(edit), Ok(&b"ad"[..]));
        assert_eq!(COPIES.load(Ordering::Relaxed), copies);
    }
    user.send_message(edit, EM_LIMITTEXT, 3, 0).unwrap();
    assert_eq!(user.replace_edit_selection(edit, b"XYZ"), Ok(false));
    assert_eq!(BEEPS.load(Ordering::Relaxed), 1);
    assert_eq!(user.get_edit_selection(edit), Ok((1, 1)));
    user.send_message(edit, WM_PASTE, 0, 0).unwrap();
    assert_eq!(BEEPS.load(Ordering::Relaxed), 2);
    assert_eq!(user.get_window_text(edit), Ok(&b"ad"[..]));
    user.send_message(edit, EM_LIMITTEXT, 4, 0).unwrap();
    user.send_message(edit, WM_KEYDOWN, 0x2d, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"aXYd"[..]));
    assert_eq!(user.replace_edit_selection(edit, b""), Ok(false));
    assert_eq!(BEEPS.load(Ordering::Relaxed), 2);

    user.set_window_text(edit, b"aXYd").unwrap();
    user.set_edit_selection(edit, 2, 2).unwrap();
    user.set_window_data(edit, 3).unwrap();
    assert_eq!(user.send_message(edit, EM_GETMODIFY, 0, 0), Ok(0));
    user.send_message(edit, WM_KEYDOWN, 0x2e, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"aXYd"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((2, 2)));
    assert_eq!(user.send_message(edit, EM_GETMODIFY, 0, 0), Ok(1));
    assert_eq!(COPIES.load(Ordering::Relaxed), 3);
}

#[test]
fn multiline_line_queries_use_byte_offsets_and_copy_only_the_requested_row() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 48),
        title: b"abcd\r\n\xe9Z\r\n", visible: true,
    }, ES_MULTILINE).unwrap();
    for (index, length) in [(0, 4), (4, 4), (5, 4), (6, 2), (9, 2), (10, 0), (11, 0)] {
        assert_eq!(user.send_message(edit, EM_LINELENGTH, index, 0), Ok(length));
    }
    for (anchor, cursor) in [(1, 7), (7, 1)] {
        user.set_edit_selection(edit, anchor, cursor).unwrap();
        assert_eq!(user.send_message(edit, EM_LINELENGTH, u32::MAX, 0), Ok(2));
        assert_eq!(user.send_message(edit, EM_LINEINDEX, u32::MAX, 0), Ok(0));
    }
    let mut output = [0xff; 4];
    assert_eq!(user.get_edit_line(edit, 0, &mut output[..1]), Ok(1));
    assert_eq!(output, [b'a', 0xff, 0xff, 0xff]);
    assert_eq!(user.get_edit_line(edit, 1, &mut output), Ok(2));
    assert_eq!(output, [0xe9, b'Z', 0xff, 0xff]);
    assert_eq!(user.get_edit_line(edit, 0, &mut []), Ok(0));
    assert_eq!(user.get_edit_line(edit, 2, &mut output), Ok(0));
    assert_eq!(user.get_edit_line(edit, u32::MAX, &mut output), Ok(0));
    assert_eq!(output, [0xe9, b'Z', 0xff, 0xff]);
}

#[test]
fn multiline_selection_length_accounts_for_the_first_row_separator() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 40, 45),
        title: b"", visible: true,
    }, ES_MULTILINE).unwrap();
    for (text, format_lines, end, expected) in [
        (&b"ab cdef"[..], false, 4, 6),
        (&b"ab \r\ncdef"[..], false, 6, 4),
        (&b"ab cdef"[..], true, 7, 3),
    ] {
        user.set_window_text(edit, text).unwrap();
        if format_lines {
            assert_eq!(user.send_message(edit, EM_FMTLINES, 1, 0), Ok(1));
            assert_eq!(user.get_window_text(edit), Ok(&b"ab \r\r\ncdef"[..]));
        }
        user.set_edit_selection(edit, end, 1).unwrap();
        assert_eq!(user.send_message(edit, EM_LINELENGTH, u32::MAX, 0), Ok(expected));
        user.set_edit_selection(edit, 1, 2).unwrap();
        assert_eq!(user.send_message(edit, EM_LINELENGTH, 0xffff, 0), Ok(2));
    }
    user.set_edit_selection(edit, 0, 10).unwrap();
    assert_eq!(user.send_message(edit, EM_LINELENGTH, u32::MAX, 0), Ok(-1));
}

#[test]
fn single_line_scrolling_leaves_a_third_of_the_view_at_each_crossed_edge() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(
        RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap(),
    ).unwrap();
    gdi.select_font(dc, font).unwrap();
    let cell = gdi.text_metrics(dc).unwrap().average_width as i32;
    let edit_spec = WindowSpec {
        class: ClassHandle::EDIT,
        parent: Some(parent),
        rect: Rect::new(0, 0, 9 * cell, 30),
        title: b"0123456789ABCDEFGHIJ",
        visible: true,
    };
    let edit = user.create_window_with_styles(edit_spec, ES_AUTOHSCROLL).unwrap();
    assert_eq!(user.get_window_long(edit, GWL_STYLE).unwrap() & ES_AUTOHSCROLL, ES_AUTOHSCROLL);
    user.set_focus(Some(edit)).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();

    for (index, column) in [(15, 6), (8, 3), (14, 9), (15, 6), (1, 1)] {
        user.set_edit_selection(edit, index, index).unwrap();
        user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
        assert_eq!(user.get_caret_pos(), Some(Point::new(column * cell, 0)));
    }

    user.set_edit_selection(edit, 15, 15).unwrap();
    user.show_window(edit, false).unwrap();
    user.set_edit_selection(edit, 1, 1).unwrap();
    user.set_edit_selection(edit, 12, 12).unwrap();
    user.show_window(edit, true).unwrap();
    user.set_focus(Some(edit)).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::new(3 * cell, 0)));

    let fixed = user.create_window_with_styles(edit_spec, WS_CHILD).unwrap();
    assert_eq!(user.get_window_long(fixed, GWL_STYLE).unwrap() & ES_AUTOHSCROLL, 0);
    user.set_focus(Some(fixed)).unwrap();
    user.set_edit_selection(fixed, 15, 15).unwrap();
    user.paint(fixed, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), None);
    user.set_edit_selection(fixed, 2, 2).unwrap();
    user.paint(fixed, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::new(2 * cell, 0)));
}

#[test]
fn horizontal_edit_commands_share_the_viewport_with_paint_and_hit_testing() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, |user, message| {
        if message.id == WM_COMMAND && message.lparam == EN_HSCROLL {
            user.set_window_data(message.window.unwrap(), EN_HSCROLL as u32).unwrap();
        }
        user.def_window_proc(message)
    });
    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(
        RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap(),
    ).unwrap();
    gdi.select_font(dc, font).unwrap();
    let cell = gdi.text_metrics(dc).unwrap().average_width as i32;
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 9 * cell, 35),
        title: b"0123456789A", visible: true,
    }, ES_AUTOHSCROLL | WS_HSCROLL).unwrap();
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(edit, gdi, dc, |_, _, _| unreachable!()).unwrap();
    };
    user.set_focus(Some(edit)).unwrap();
    paint(&mut user, &mut gdi);
    let send = |user: &mut User, request, position| user.send_message(edit, WM_HSCROLL, request, position);
    assert_eq!(send(&mut user, SB_LINEUP, 0), Ok(0x1ffff));
    assert_eq!(send(&mut user, SB_LINEDOWN, 0), Ok(0x10001));
    assert_eq!(send(&mut user, SB_PAGEDOWN, 0), Ok(0x10000));
    assert_eq!(send(&mut user, WM_USER + 14, 0), Ok(0x1000a));
    assert_eq!(send(&mut user, SB_THUMBTRACK, 100), Ok(0));
    assert_eq!(send(&mut user, SB_THUMBPOSITION, 50), Ok(0x10000));
    assert_eq!(send(&mut user, WM_USER + 14, 0), Ok(0x10032));
    let bar = ScrollBarTarget::Window(ScrollOrientation::Horizontal);
    assert_eq!(user.get_scroll_pos_for(edit, bar), Ok(50));
    assert_eq!(user.window_data(parent), Ok(EN_HSCROLL as u32));
    assert_eq!(user.get_edit_selection(edit), Ok((0, 0)));
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), None);
    user.post_mouse(WM_LBUTTONDOWN, Point::new(cell, 1), 1).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    user.post_mouse(WM_LBUTTONUP, Point::new(cell, 1), 0).unwrap();
    dispatch_next(&mut user, WM_LBUTTONUP);
    assert_eq!(user.get_edit_selection(edit), Ok((6, 6)));
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_caret_pos(), Some(Point::new(cell, 0)));
    assert_eq!(send(&mut user, WM_USER + 6, i32::MAX), Ok(0x10005));
    assert_eq!(send(&mut user, WM_USER + 14, 0), Ok(0x10064));

    user.destroy_window(edit).unwrap();
    let multi = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 55),
        title: b"BA\r\nAB", visible: true,
    }, ES_MULTILINE).unwrap();
    user.set_focus(Some(parent)).unwrap();
    user.paint(multi, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::WHITE));
    assert_eq!(user.send_message(multi, WM_HSCROLL, SB_LINEDOWN, 0), Ok(0x10001));
    user.paint(multi, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::BLACK));
    user.post_mouse(WM_LBUTTONDOWN, Point::new(0, 1), 1).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    assert_eq!(user.get_edit_selection(multi), Ok((1, 1)));
}

#[test]
fn multiline_scrolling_keeps_mouse_caret_and_paint_on_the_same_row() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 45),
        title: b"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng", visible: true,
    }, ES_MULTILINE | ES_AUTOVSCROLL).unwrap();
    user.set_focus(Some(edit)).unwrap();
    assert_eq!(user.send_message(edit, WM_VSCROLL, SB_PAGEDOWN, 0), Ok(0x10002));
    assert_eq!(user.get_edit_selection(edit), Ok((0, 0)));
    user.post_mouse(WM_LBUTTONDOWN, Point::new(0, 1), 1).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    assert_eq!(user.get_edit_selection(edit), Ok((6, 6)));
    user.send_message(edit, WM_KEYDOWN, 0x22, 0).unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((12, 12)));
    user.send_message(edit, WM_KEYDOWN, 0x21, 0).unwrap();
    assert_eq!(user.get_edit_selection(edit), Ok((6, 6)));
    let mut gdi = Gdi::new();
    let mut pixels = [0; 120 * 60];
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap()).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::new(0, 0)));
    user.send_message(edit, WM_VSCROLL, SB_LINEDOWN, 0).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), None);
    user.set_window_text(edit, b"\r\nA\r\n\r\nA\r\nA").unwrap();
    user.set_focus(Some(parent)).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::WHITE));
    user.send_message(edit, WM_VSCROLL, SB_LINEDOWN, 0).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::BLACK));
}

#[test]
fn multiline_edit_bounds_drag_motion_and_finishes_selection_on_right_release() {
    let mut user = User::new(120, 90);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 40),
        title: b"a\r\nb\r\nc\r\nd\r\ne", visible: true,
    }, ES_MULTILINE).unwrap();
    user.post_mouse(WM_LBUTTONDOWN, Point::new(0, 1), MK_LBUTTON).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    assert_eq!(user.get_capture(), Some(edit));

    user.post_mouse(WM_MOUSEMOVE, Point::new(0, 80), MK_LBUTTON).unwrap();
    dispatch_next(&mut user, WM_MOUSEMOVE);
    assert_eq!(user.get_edit_selection(edit), Ok((0, 6)));

    user.post_mouse(WM_RBUTTONUP, Point::new(0, 80), MK_LBUTTON).unwrap();
    dispatch_next(&mut user, WM_RBUTTONUP);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_edit_selection(edit), Ok((0, 6)));
}

#[test]
fn edit_scroll_copies_pixels_under_the_caret_and_keeps_application_hides() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 60),
        title: b"A\r\nA \r\nB", visible: true,
    }, ES_MULTILINE).unwrap();
    let mut gdi = Gdi::new();
    let mut pixels = [0; 120 * 60];
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    let x = metrics.average_width as i32;
    let height = metrics.height as i32;
    user.set_focus(Some(edit)).unwrap();
    user.set_edit_selection(edit, 4, 4).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::new(x, height)));

    let old = Point::new(x, height + 2);
    let new = Point::new(x, 2);
    let marker = ColorRef::rgb(0, 255, 0);
    let inverted = ColorRef::rgb(255, 0, 255);
    // Seed the color that a visible inverted caret shows over the marker.
    gdi.set_pixel(dc, old, inverted).unwrap();

    let down = Message::window(edit, WM_VSCROLL, SB_LINEDOWN, 0);
    assert_eq!(user.dispatch_message_on_display(down, &mut gdi, dc), Ok(0x10001));
    assert_eq!(user.get_caret_pos(), Some(Point::new(x, 0)));
    assert_eq!(gdi.get_pixel(dc, new), Ok(inverted));
    assert_eq!(user.get_update_rect(edit), Ok(None));

    assert_eq!(user.hide_caret(Some(edit)), Ok(true));
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    gdi.set_pixel(dc, new, marker).unwrap();

    let up = Message::window(edit, WM_VSCROLL, SB_LINEUP, 0);
    assert_eq!(user.dispatch_message_on_display(up, &mut gdi, dc), Ok(0x1ffff));
    assert_eq!(user.get_caret_pos(), Some(Point::new(x, height)));
    assert_eq!(gdi.get_pixel(dc, old), Ok(marker));
    assert_eq!(user.get_update_rect(edit), Ok(None));
}

#[test]
fn edit_scroll_on_display_copies_existing_pixels_and_paints_the_exposed_strip() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, |user, message| {
        let window = message.window.unwrap();
        if message.id == WM_COMMAND && message.lparam == EN_VSCROLL {
            user.set_window_data(window, 1).unwrap();
        } else if message.id == WM_CTLCOLOR && user.window_data(window) == Ok(1) {
            user.set_window_data(window, 2).unwrap();
        }
        user.def_window_proc(message)
    });
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 60),
        title: b"abcd\r\nefgh\r\nijkl\r\nmnop\r\nqrst", visible: true,
    }, ES_MULTILINE | WS_VSCROLL).unwrap();
    let mut gdi = Gdi::new();
    let mut pixels = [0; 120 * 60];
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = gdi.create_raster_font(RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap())
        .unwrap();
    gdi.select_font(dc, font).unwrap();
    let metrics = gdi.text_metrics(dc).unwrap();
    let height = metrics.height as i32;
    let width = metrics.average_width as i32;
    let marker = ColorRef::rgb(255, 0, 0);
    let target = Point::new(40, 1);
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();

    let exposed = Point::new(target.x, 59);
    let background = gdi.get_pixel(dc, exposed).unwrap();
    gdi.set_pixel(dc, exposed, marker).unwrap();
    gdi.set_pixel(dc, Point::new(target.x, target.y + height), marker).unwrap();
    let vertical = Message::window(edit, WM_VSCROLL, SB_LINEDOWN, 0);
    assert_eq!(user.dispatch_message_on_display(vertical, &mut gdi, dc), Ok(0x10001));
    assert_eq!(gdi.get_pixel(dc, target), Ok(marker));
    assert_eq!(gdi.get_pixel(dc, exposed), Ok(background));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert_eq!(user.window_data(parent), Ok(2));
    assert!(user.take_display_redraw());
    assert!(!user.take_display_redraw());

    gdi.set_pixel(dc, target, ColorRef::BLACK).unwrap();
    gdi.set_pixel(dc, Point::new(target.x, target.y + height), marker).unwrap();
    let arrow = Point::new(74, 56);
    user.post_mouse(WM_LBUTTONDOWN, arrow, 1).unwrap();
    let press = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!((press.id, press.wparam), (WM_NCLBUTTONDOWN, HTVSCROLL as u32));
    user.dispatch_message_on_display(press, &mut gdi, dc).unwrap();
    assert_eq!(user.get_capture(), Some(edit));
    assert_eq!(gdi.get_pixel(dc, target), Ok(marker));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();

    gdi.set_pixel(dc, target, ColorRef::BLACK).unwrap();
    gdi.set_pixel(dc, Point::new(target.x, target.y + height), marker).unwrap();
    let timers = MessageFilter::from_oem_bounds(Some(edit), WM_SYSTIMER, WM_SYSTIMER);
    user.advance_time(199).unwrap();
    assert!(user.peek_message(timers, true).is_none());
    user.advance_time(200).unwrap();
    let repeat = user.peek_message(timers, true).unwrap();
    assert_eq!(repeat.wparam, 0xfffe);
    assert_eq!(user.dispatch_message_on_display(repeat, &mut gdi, dc), Ok(0));
    assert_eq!(gdi.get_pixel(dc, target), Ok(marker));
    assert_eq!(user.get_update_rect(edit), Ok(None));

    user.set_system_timer(Some(edit), 0xfffe, 50, Some(|_, _| 91)).unwrap();
    user.advance_time(250).unwrap();
    let custom = user.peek_message(timers, true).unwrap();
    assert_eq!(user.dispatch_message_on_display(custom, &mut gdi, dc), Ok(91));

    user.post_mouse(WM_LBUTTONUP, arrow, 0).unwrap();
    let release = user.peek_message(MessageFilter::default(), true).unwrap();
    user.dispatch_message_on_display(release, &mut gdi, dc).unwrap();
    assert_eq!(user.get_capture(), None);
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();

    let shifted = Point::new(target.x, target.y + 3 * height);
    gdi.set_pixel(dc, target, marker).unwrap();
    gdi.set_pixel(dc, shifted, ColorRef::BLACK).unwrap();
    let thumb = Point::new(74, 42);
    let top = Point::new(74, 17);
    for (event, point) in [(WM_LBUTTONDOWN, thumb), (WM_MOUSEMOVE, top)] {
        user.post_mouse(event, point, 1).unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        user.dispatch_message_on_display(message, &mut gdi, dc).unwrap();
    }
    assert_eq!(user.get_capture(), Some(edit));
    assert_eq!(gdi.get_pixel(dc, shifted), Ok(ColorRef::BLACK));
    user.post_mouse(WM_LBUTTONUP, top, 0).unwrap();
    let release = user.peek_message(MessageFilter::default(), true).unwrap();
    user.dispatch_message_on_display(release, &mut gdi, dc).unwrap();
    assert_eq!(user.get_capture(), None);
    assert_eq!(gdi.get_pixel(dc, shifted), Ok(marker));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();

    gdi.set_pixel(dc, target, ColorRef::BLACK).unwrap();
    gdi.set_pixel(dc, Point::new(target.x + width, target.y), marker).unwrap();
    let horizontal = Message::window(edit, WM_HSCROLL, SB_LINEDOWN, 0);
    assert_eq!(user.dispatch_message_on_display(horizontal, &mut gdi, dc), Ok(0x10001));
    assert_eq!(gdi.get_pixel(dc, target), Ok(marker));
    assert_eq!(user.get_update_rect(edit), Ok(None));

    assert_eq!(user.send_message(edit, WM_HSCROLL, SB_LINEUP, 0), Ok(0x1ffff));
    assert_eq!(user.get_update_rect(edit), Ok(Some(Rect::new(0, 0, 68, 60))));
}

#[test]
fn edit_scroll_with_popup_sends_paint_and_never_copies_pixels_from_under_it() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 60),
        title: b"a\r\nAAAAA \r\nc", visible: true,
    }, ES_MULTILINE).unwrap();
    let mut gdi = Gdi::new();
    let mut pixels = [0; 120 * 60];
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let height = gdi.text_metrics(dc).unwrap().height as i32;
    user.set_focus(Some(edit)).unwrap();
    user.set_edit_selection(edit, 8, 8).unwrap();
    user.paint(edit, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(user.get_caret_pos(), Some(Point::new(40, height)));

    let popup_rect = Rect::new(40, height, 64, 2 * height);
    let popup_class = user.find_class(b"Parent").unwrap();
    let popup = user.create_popup_window(WindowSpec {
        class: popup_class, parent: None, rect: popup_rect, title: b"", visible: true,
    }, Some(parent)).unwrap();
    let popup_color = ColorRef::rgb(255, 0, 0);
    gdi.fill_solid_rect(dc, popup_rect, popup_color).unwrap();
    assert!(user.any_popup());

    user.set_windows_hook(WH_CALLWNDPROC, Some(|user, message, _| {
        if message.id == WM_PAINT {
            if let Some(parent) = message.window.and_then(|window| user.get_parent(window).ok().flatten()) {
                user.set_window_data(parent, 1).unwrap();
            }
        }
        false
    })).unwrap();
    let target = Point::new(42, 2);
    let background = gdi.get_pixel(dc, target).unwrap();
    let marker = ColorRef::rgb(0, 255, 0);
    gdi.set_pixel(dc, Point::new(66, height + 2), marker).unwrap();

    let scroll = Message::window(edit, WM_VSCROLL, SB_LINEDOWN, 0);
    assert_eq!(user.dispatch_message_on_display(scroll, &mut gdi, dc), Ok(0x10001));
    assert_eq!(user.window_data(parent), Ok(1));
    assert_eq!(user.get_update_rect(edit), Ok(None));
    assert_eq!(gdi.get_pixel(dc, target), Ok(background));
    assert_eq!(gdi.get_pixel(dc, Point::new(66, 2)), Ok(marker));
    assert_eq!(user.get_caret_pos(), Some(Point::new(40, 0)));
    assert_eq!(gdi.get_pixel(dc, Point::new(40, height + 2)), Ok(popup_color));
    user.destroy_window(popup).unwrap();
}

#[test]
fn vertical_edit_scroll_retains_oem_boundary_replies_and_notifies_the_parent() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, |user, message| {
        if message.id == WM_COMMAND && message.lparam == EN_VSCROLL {
            let window = message.window.unwrap();
            let count = user.window_data(window).unwrap();
            user.set_window_data(window, count + 1).unwrap();
        }
        user.def_window_proc(message)
    });
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 60),
        title: b"a\r\nb\r\nc\r\nd", visible: true,
    }, ES_MULTILINE | WS_VSCROLL).unwrap();

    let send = |user: &mut User, request, position| user.send_message(edit, WM_VSCROLL, request, position);
    assert_eq!(send(&mut user, SB_LINEUP, 0), Ok(0x1ffff));
    assert_eq!(send(&mut user, SB_LINEDOWN, 0), Ok(0x10001));
    assert_eq!(send(&mut user, SB_LINEDOWN, 0), Ok(0x10001));
    assert_eq!(send(&mut user, WM_USER + 14, 0), Ok(0x10064));
    assert_eq!(user.window_data(parent), Ok(3));
    assert_eq!(send(&mut user, SB_LINEDOWN, 0), Ok(0x10000));
    assert_eq!(send(&mut user, SB_THUMBPOSITION, 100), Ok(0x10000));
    assert_eq!(send(&mut user, WM_USER + 14, 0), Ok(0x10096));
    assert_eq!(send(&mut user, SB_THUMBPOSITION, 0), Ok(0x10000));
    assert_eq!(send(&mut user, WM_USER + 14, 0), Ok(0x10000));
    assert_eq!(user.window_data(parent), Ok(6));

    user.send_message(edit, WM_SETREDRAW, 0, 0).unwrap();
    assert_eq!(send(&mut user, WM_USER + 6, i32::MAX), Ok(0x10002));
    assert_eq!(send(&mut user, WM_USER + 14, 0), Ok(0x10064));
    assert_eq!(user.window_data(parent), Ok(6));
    user.set_window_text(edit, b"a\r\nb").unwrap();
    assert_eq!(send(&mut user, SB_THUMBPOSITION, 100), Ok(0x10000));
    assert_eq!(send(&mut user, WM_USER + 14, 0), Ok(0x10000));
}

#[test]
fn edit_scroll_consumes_matching_arrow_repeats_until_the_next_key() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 60),
        title: b"a\r\nb\r\nc\r\nd\r\ne", visible: true,
    }, ES_MULTILINE | WS_VSCROLL).unwrap();
    user.set_focus(Some(edit)).unwrap();
    let down = 0x28;
    let other = 0x41;
    let filter = MessageFilter::from_oem_bounds(None, WM_KEYDOWN, WM_KEYUP);
    user.post_key_scan(down, 0x50, KeyModifiers::default()).unwrap();
    user.post_key(down, true).unwrap();
    user.post_key(other, true).unwrap();

    assert_eq!(user.send_message(edit, WM_VSCROLL, WM_USER + 6, 1), Ok(0x10001));
    assert_eq!(user.get_edit_selection(edit), Ok((6, 6)));
    assert_eq!(user.send_message(edit, WM_VSCROLL, WM_USER + 14, 0), Ok(0x10064));
    let next = user.peek_message(filter, true).unwrap();
    assert_eq!((next.id, next.wparam), (WM_KEYDOWN, other));

    // The key is physically down again, but its previous release is still first in the queue.
    user.post_key(down, false).unwrap();
    user.post_key(down, true).unwrap();
    assert_eq!(user.send_message(edit, WM_VSCROLL, WM_USER + 6, 1), Ok(0x10000));
    let next = user.peek_message(filter, true).unwrap();
    assert_eq!((next.id, next.wparam), (WM_KEYUP, down));
    let next = user.peek_message(filter, true).unwrap();
    assert_eq!((next.id, next.wparam), (WM_KEYDOWN, down));
}

#[test]
fn edit_scroll_imports_held_input_and_leaves_the_release_pending() {
    let mut user = User::new(120, 60).with_edit_input_yield(|user| {
        let edit = user.get_focus().unwrap();
        let tries = user.window_data(edit)? + 1;
        user.set_window_data(edit, tries)?;
        if user.get_capture() == Some(edit) {
            if tries == 2 {
                user.post_mouse(WM_LBUTTONUP, Point::new(4, 4), 0)?;
            }
        } else {
            user.post_key(0x27, tries == 1)?;
        }
        Ok(())
    });
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_edit(EditSpec {
        parent, rect: Rect::new(0, 0, 80, 24), text: b"abcdef", visible: true, id: EDIT_ID,
    }).unwrap();
    user.set_focus(Some(edit)).unwrap();
    let keys = MessageFilter::from_oem_bounds(Some(edit), WM_KEYDOWN, WM_KEYUP);
    user.post_key(0x27, true).unwrap();
    assert_eq!(user.peek_message(keys, true).unwrap().id, WM_KEYDOWN);
    let scroll = |user: &mut User| user.send_message(edit, WM_HSCROLL, WM_USER + 6, 1);
    let percent = |user: &mut User| user.send_message(edit, WM_HSCROLL, WM_USER + 14, 0);
    assert_eq!(scroll(&mut user), Ok(0x10001));
    assert_eq!(percent(&mut user), Ok(0x10028));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 1)));
    assert_eq!(user.peek_message(keys, true).unwrap().id, WM_KEYUP);

    user.set_window_text(edit, b"abcdef").unwrap();
    user.set_window_data(edit, 0).unwrap();
    user.post_mouse(WM_LBUTTONDOWN, Point::new(4, 4), MK_LBUTTON).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    let selection = user.get_edit_selection(edit).unwrap();
    assert_eq!(scroll(&mut user), Ok(0x10001));
    assert_eq!(percent(&mut user), Ok(0x10028));
    assert_eq!(user.get_edit_selection(edit), Ok(selection));
    assert_eq!(user.get_capture(), Some(edit));
    dispatch_next(&mut user, WM_LBUTTONUP);
    assert_eq!(user.get_capture(), None);

    user.set_window_text(edit, b"a").unwrap();
    user.set_window_data(edit, 0).unwrap();
    user.post_mouse(WM_LBUTTONDOWN, Point::new(4, 4), MK_LBUTTON).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    assert_eq!(scroll(&mut user), Ok(0x10000));
    assert_eq!(user.window_data(edit), Ok(1));
    assert_eq!(user.get_capture(), Some(edit));

    user.set_window_text(edit, b"abcdef").unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(8, 4), MK_LBUTTON).unwrap();
    user.post_key(0x27, true).unwrap();
    user.post_key(0x41, true).unwrap();
    assert_eq!(scroll(&mut user), Ok(0x10001));
    assert_eq!(percent(&mut user), Ok(0x10028));
    assert_eq!(user.get_edit_selection(edit), Ok((1, 1)));
    let pointer = MessageFilter::from_oem_bounds(Some(edit), WM_MOUSEMOVE, WM_MOUSEMOVE);
    assert_eq!(user.peek_message(pointer, true).unwrap().screen_point, Point::new(8, 4));
    assert_eq!(user.peek_message(keys, true).unwrap().wparam, 0x41);
}

#[test]
fn edit_page_down_handles_text_replaced_by_the_scroll_notification() {
    let mut user = User::new(120, 60);
    user.set_oem_lead_bytes(OemLeadBytes::new([0x81, 0x9f], [0xe0, 0xfc]));
    let parent = parent(&mut user, |user, message| {
        if message.id == WM_COMMAND && message.lparam == EN_VSCROLL {
            user.set_window_text(message.source_window.unwrap(), b"").unwrap();
        }
        user.def_window_proc(message)
    });
    let text = b"a\r\nb\r\nc\r\nd";
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 60),
        title: text, visible: true,
    }, ES_MULTILINE | ES_AUTOVSCROLL | WS_VSCROLL).unwrap();
    let end = text.len() as u32;
    user.set_edit_selection(edit, end, end).unwrap();

    assert_eq!(user.send_message(edit, WM_KEYDOWN, 0x22, 0), Ok(0));
    assert_eq!(user.get_edit_selection(edit), Ok((0, 0)));
}

#[test]
fn edit_scroll_thumb_commits_the_row_on_release() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 80, 60),
        title: b"a\r\nb\r\nc\r\nd\r\ne\r\nf\r\ng", visible: true,
    }, ES_MULTILINE | WS_VSCROLL).unwrap();
    let bar = ScrollBarTarget::Window(ScrollOrientation::Vertical);
    assert_eq!(user.get_client_rect(edit), Ok(Rect::new(0, 0, 68, 60)));
    assert_eq!(user.send_message(edit, WM_VSCROLL, SB_THUMBPOSITION, 25), Ok(0x10000));
    assert_eq!(user.get_scroll_pos_for(edit, bar), Ok(40));
    user.send_message(edit, WM_VSCROLL, SB_THUMBPOSITION, 0).unwrap();
    user.post_mouse(WM_LBUTTONDOWN, Point::new(75, 15), 1).unwrap();
    dispatch_next(&mut user, WM_NCLBUTTONDOWN);
    assert_eq!(user.get_capture(), Some(edit));
    user.post_mouse(WM_MOUSEMOVE, Point::new(75, 48), 1).unwrap();
    dispatch_next(&mut user, WM_MOUSEMOVE);
    assert_eq!(user.get_scroll_pos_for(edit, bar), Ok(0));
    user.post_mouse(WM_LBUTTONUP, Point::new(75, 48), 0).unwrap();
    dispatch_next(&mut user, WM_LBUTTONUP);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_scroll_pos_for(edit, bar), Ok(100));
    user.post_mouse(WM_LBUTTONDOWN, Point::new(1, 1), 1).unwrap();
    dispatch_next(&mut user, WM_LBUTTONDOWN);
    assert_eq!(user.get_edit_selection(edit), Ok((18, 18)));
    user.set_window_text(edit, b"new").unwrap();
    assert_eq!(user.get_scroll_pos_for(edit, bar), Ok(0));
}

#[test]
fn edit_places_mouse_and_keyboard_on_oem_character_boundaries() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_window_with_styles(WindowSpec {
        class: ClassHandle::EDIT, parent: Some(parent), rect: Rect::new(0, 0, 100, 60),
        title: b"a\r\n\x81\x82Z\x81", visible: true,
    }, ES_MULTILINE).unwrap();

    for (profile, expected) in [
        (OemLeadBytes::SINGLE_BYTE, 4),
        (OemLeadBytes::new([0x81, 0x9f], [0xe0, 0xfc]), 3),
    ] {
        user.set_oem_lead_bytes(profile);
        for id in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
            user.post_mouse(id, Point::new(9, 17), u32::from(id == WM_LBUTTONDOWN)).unwrap();
            dispatch_next(&mut user, id);
            assert_eq!(user.get_edit_selection(edit), Ok((expected, expected)));
        }
    }
    for (key, expected) in [(0x27, 5), (0x27, 6), (0x27, 6), (0x25, 5), (0x25, 3)] {
        user.send_message(edit, WM_KEYDOWN, key, 0).unwrap();
        assert_eq!(user.get_edit_selection(edit), Ok((expected, expected)));
    }
    user.send_message(edit, WM_KEYDOWN, 0x2e, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"a\r\nZ\x81"[..]));
}

#[test]
fn edit_pairs_character_messages_before_applying_the_text_limit() {
    let mut user = User::new(120, 60).with_edit_input_yield(|user| {
        let edit = user.get_focus().unwrap();
        let tries = user.window_data(edit)? + 1;
        user.set_window_data(edit, tries)?;
        if tries == 9 {
            user.post_message(Message::window(edit, WM_CHAR, 0x82, 0))?;
        }
        Ok(())
    });
    let parent = parent(&mut user, |user, message| {
        if message.id == WM_COMMAND && message.lparam == EN_CHANGE {
            let parent = message.window.unwrap();
            user.set_window_data(parent, user.window_data(parent).unwrap() + 1).unwrap();
        }
        user.def_window_proc(message)
    });
    let edit = user.create_edit(EditSpec {
        parent, rect: Rect::new(0, 0, 80, 24), text: b"", visible: true, id: EDIT_ID,
    }).unwrap();
    user.set_focus(Some(edit)).unwrap();
    user.set_oem_lead_bytes(OemLeadBytes::new([0x81, 0x9f], [0xe0, 0xfc]));
    let other = Message::window(parent, WM_CHAR, b'Z' as u32, 0);
    user.post_message(other).unwrap();
    user.send_message(edit, WM_CHAR, 0x81, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"\x81\x82"[..]));
    assert_eq!(user.get_edit_selection(edit), Ok((2, 2)));
    assert_eq!(user.window_data(edit), Ok(9));
    assert_eq!(user.window_data(parent), Ok(1));
    let next = user.peek_message(MessageFilter::from_oem_bounds(None, WM_CHAR, WM_CHAR), true).unwrap();
    assert_eq!((next.window, next.wparam), (other.window, other.wparam));

    user.send_message(edit, EM_LIMITTEXT, 3, 0).unwrap();
    user.post_message(Message::window(edit, WM_CHAR, 0x83, 0)).unwrap();
    user.send_message(edit, WM_CHAR, 0x81, 0).unwrap();
    assert_eq!(user.get_window_text(edit), Ok(&b"\x81\x82"[..]));
    assert_eq!(user.window_data(edit), Ok(9));
    assert_eq!(user.window_data(parent), Ok(1));

    user.send_message(edit, WM_CHAR, 0x81, 0).unwrap();
    assert_eq!(user.window_data(edit), Ok(18));
    assert_eq!(user.get_window_text(edit), Ok(&b"\x81\x82"[..]));
    assert_eq!(user.window_data(parent), Ok(1));
}

#[test]
fn edit_hit_testing_at_end_counts_a_dangling_lead_as_two_cells() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let edit = user.create_edit(EditSpec {
        parent, rect: Rect::new(0, 0, 100, 30), text: b"x\x81", visible: true, id: EDIT_ID,
    }).unwrap();
    user.set_oem_lead_bytes(OemLeadBytes::new([0x81, 0x9f], [0xe0, 0xfc]));
    for (text, expected) in [(&b"x\x81"[..], 1), (&b"x\x81A"[..], 3)] {
        user.set_window_text(edit, text).unwrap();
        for id in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
            user.post_mouse(id, Point::new(80, 5), u32::from(id == WM_LBUTTONDOWN)).unwrap();
            dispatch_next(&mut user, id);
            assert_eq!(user.get_edit_selection(edit), Ok((expected, expected)));
        }
    }
}
