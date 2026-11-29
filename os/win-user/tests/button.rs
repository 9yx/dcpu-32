use dcpu32_gdi::{font::RasterFont, ColorRef, Gdi};
use dcpu32_win_user::*;

const CONTROL_ID: u32 = 0xabcd_1234;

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

fn button(user: &mut User, parent: WindowHandle, kind: ButtonKind) -> WindowHandle {
    user.create_button(ButtonSpec {
        parent,
        rect: Rect::new(4, 4, 60, 26),
        text: b"A",
        visible: true,
        id: CONTROL_ID,
        kind,
    })
    .unwrap()
}

fn send_mouse(user: &mut User, id: u32, point: Point) {
    user.post_mouse(id, point, u32::from(id != WM_LBUTTONUP))
        .unwrap();
    dispatch_next(user, id);
}

fn send_space(user: &mut User, down: bool) {
    user.post_key(0x20, down).unwrap();
    dispatch_next(user, if down { WM_KEYDOWN } else { WM_KEYUP });
}

fn dispatch_next(user: &mut User, id: u32) {
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(message.id, id);
    user.dispatch_message(message).unwrap();
}

fn notice(user: &mut User, message: Message) -> i32 {
    if message.id == WM_COMMAND {
        assert_eq!(message.wparam, CONTROL_ID);
        assert_eq!(message.lparam, BN_CLICKED);
        assert_eq!(user.get_capture(), None);
        let source = message.source_window.unwrap();
        assert_eq!(user.get_class_name(source), Ok(&b"BUTTON"[..]));
        let parent = message.window.unwrap();
        assert_eq!(user.get_parent(source), Ok(Some(parent)));
        let checked = user.send_message(source, BM_GETCHECK, 0, 0).unwrap() as u32;
        let count = (user.window_data(parent).unwrap() >> 8) + 1;
        user.set_window_data(parent, (count << 8) | checked)
            .unwrap();
    }
    user.def_window_proc(message)
}

#[test]
fn mouse_capture_can_cancel_or_activate_a_checkbox() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, notice);
    let button = button(&mut user, parent, ButtonKind::AutoCheck);
    let inside = Point::new(7, 7);
    let outside = Point::new(75, 18);

    send_mouse(&mut user, WM_LBUTTONDOWN, inside);
    assert_eq!(user.get_focus(), Some(button));
    assert_eq!(user.get_capture(), Some(button));
    assert_eq!(user.send_message(button, BM_GETSTATE, 0, 0), Ok(0xc));
    send_mouse(&mut user, WM_MOUSEMOVE, outside);
    assert_eq!(user.send_message(button, BM_GETSTATE, 0, 0), Ok(0x8));
    send_mouse(&mut user, WM_MOUSEMOVE, inside);
    assert_eq!(user.send_message(button, BM_GETSTATE, 0, 0), Ok(0xc));
    send_mouse(&mut user, WM_LBUTTONUP, outside);
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.window_data(parent), Ok(0));

    send_mouse(&mut user, WM_LBUTTONDOWN, inside);
    user.set_capture(parent).unwrap();
    assert_eq!(user.send_message(button, BM_GETSTATE, 0, 0), Ok(0x8));
    user.release_capture();
    send_mouse(&mut user, WM_LBUTTONUP, inside);
    assert_eq!(user.window_data(parent), Ok(0));

    send_mouse(&mut user, WM_LBUTTONDOWN, inside);
    send_mouse(&mut user, WM_LBUTTONUP, inside);
    assert_eq!(user.window_data(parent), Ok(0x101));
    assert_eq!(user.send_message(button, BM_GETCHECK, 0, 0), Ok(1));

    send_space(&mut user, true);
    user.enable_window(button, false).unwrap();
    assert_eq!(user.send_message(button, BM_GETSTATE, 0, 0), Ok(1));
    assert_eq!(user.window_data(parent), Ok(0x101));
}

#[test]
fn space_and_bm_messages_preserve_automatic_and_manual_states() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, notice);
    for (kind, states) in [
        (ButtonKind::AutoThreeState, [1, 2, 0]),
        (ButtonKind::Radio, [0, 0, 0]),
        (ButtonKind::Check, [0, 0, 0]),
    ] {
        let button = button(&mut user, parent, kind);
        user.set_focus(Some(button)).unwrap();
        user.set_window_data(parent, 0).unwrap();
        for (count, state) in states.into_iter().enumerate() {
            send_space(&mut user, true);
            send_space(&mut user, true); // Key repeat cannot click.
            send_space(&mut user, false);
            assert_eq!(
                user.window_data(parent),
                Ok(((count as u32 + 1) << 8) | state)
            );
        }
        user.send_message(button, BM_SETCHECK, 10, 0).unwrap();
        assert_eq!(
            user.send_message(button, BM_GETCHECK, 0, 0),
            Ok(if kind == ButtonKind::AutoThreeState {
                2
            } else {
                1
            })
        );
        user.destroy_window(button).unwrap();
    }
}

#[test]
fn create_window_button_uses_gdi_and_restores_the_dc() {
    let mut user = User::new(120, 60);
    let parent = parent(&mut user, User::def_window_proc);
    let class = user.find_class(b"Button").unwrap();
    assert_eq!(class, ClassHandle::BUTTON);
    let button = user
        .create_window(WindowSpec {
            class,
            parent: Some(parent),
            rect: Rect::new(4, 4, 60, 26),
            title: b"A",
            visible: true,
        })
        .unwrap();
    user.send_message(button, BM_SETCHECK, 1, 0).unwrap();
    assert_eq!(user.send_message(button, BM_GETCHECK, 0, 0), Ok(0));
    let mut pixels = [0; 120 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 60, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let color = ColorRef::rgb(11, 33, 55);
    gdi.set_text_color(dc, color).unwrap();
    for (state, pixel) in [
        (0, ColorRef::WHITE),
        (1, ColorRef::BLACK),
        (0, ColorRef::WHITE),
    ] {
        user.send_message(button, BM_SETSTATE, state, 0).unwrap();
        user.paint(button, &mut gdi, dc, |_, _, _| {
            unreachable!("BUTTON owns its paint")
        })
        .unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(6, 6)), Ok(pixel));
        assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::BLACK));
        assert_eq!(gdi.text_color(dc), Ok(color));
    }
}
