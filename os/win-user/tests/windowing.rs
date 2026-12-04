use dcpu32_gdi::{ColorRef, Gdi, Rop3};
use dcpu32_win_user::*;

#[test]
fn writing_window_type_reuses_the_oem_parent_field_and_preserves_screen_geometry() {
    let mut user = User::new(120, 100);
    let class = user.register_class(b"Style relation", Class { procedure: |user, message| {
        if matches!(message.id, WM_MOVE | WM_SIZE | WM_SHOWWINDOW) {
            let window = message.window.unwrap();
            user.set_window_data(window, user.window_data(window).unwrap() + 1).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let owner = window(&mut user, class, None, Rect::new(10, 12, 95, 78));
    let child = window(&mut user, class, Some(owner), Rect::new(2, 4, 20, 19));
    let grandchild = window(&mut user, class, Some(child), Rect::new(2, 3, 10, 11));
    let bounds = user.get_window_rect(child);
    let inner = user.get_window_rect(grandchild);
    let messages = user.window_data(child);
    let mask = WS_CHILD | WS_POPUP;
    let mut style = user.get_window_long(child, GWL_STYLE).unwrap();
    assert_eq!(style & mask, WS_CHILD);
    for (kind, parent, structural) in [
        (WS_POPUP, Some(owner), false),
        (0, None, false),
        (WS_POPUP | WS_CHILD, Some(owner), false),
        (WS_CHILD, Some(owner), true),
    ] {
        let next = (style & !mask) | kind;
        assert_eq!(user.set_window_long(child, GWL_STYLE, next), Ok(style));
        assert_eq!(user.get_window_long(child, GWL_STYLE), Ok(next));
        assert_eq!(user.get_parent(child), Ok(parent));
        assert_eq!(user.is_child(owner, child), structural);
        assert_eq!(user.is_child(owner, grandchild), structural);
        assert_eq!(user.get_window_rect(child), bounds);
        assert_eq!(user.get_window_rect(grandchild), inner);
        assert_eq!(user.window_data(child), messages);
        style = next;
    }

    user.move_window(owner, Rect::new(20, 22, 105, 88)).unwrap();
    let bounds = bounds.unwrap();
    assert_eq!(user.get_window_rect(child), Ok(Rect::new(bounds.left + 10, bounds.top + 10, bounds.right + 10, bounds.bottom + 10)));
}

#[test]
fn frame_changes_notify_descendants_after_shifting_the_client_area() {
    let mut user = User::new(120, 100);
    let class = user.register_class(b"Frame tree", Class { procedure: |user, message| {
        if message.id == WM_MOVE {
            let window = message.window.unwrap();
            assert_eq!(user.client_to_screen(window, Point::default()), Ok(message.client_point));
            user.set_window_data(window, user.window_data(window).unwrap() + 1).unwrap();
        }
        user.def_window_proc(message)
    }}).unwrap();
    let parent = window(&mut user, class, None, Rect::new(10, 10, 70, 60));
    let child = window(&mut user, class, Some(parent), Rect::new(4, 5, 40, 35));
    user.set_window_data(child, 0).unwrap();
    let style = user.get_window_long(parent, GWL_STYLE).unwrap();
    user.set_window_long(parent, GWL_STYLE, style | WS_BORDER).unwrap();
    assert_eq!(user.window_data(child), Ok(1));
    user.set_window_long(parent, GWL_STYLE, style | WS_BORDER).unwrap();
    assert_eq!(user.window_data(child), Ok(1));
}

#[test]
fn moving_a_parent_notifies_descendants_in_depth_first_return_order() {
    use std::cell::RefCell;
    thread_local! {
        static MOVES: RefCell<Vec<(WindowHandle, Point)>> = const { RefCell::new(Vec::new()) };
    }
    let mut user = User::new(120, 100);
    let class = user.register_class(b"Move tree", Class { procedure: |user, message| {
        if message.id == WM_MOVE {
            MOVES.with_borrow_mut(|moves| moves.push((message.window.unwrap(), message.client_point)));
        }
        user.def_window_proc(message)
    }}).unwrap();
    let parent = window(&mut user, class, None, Rect::new(10, 10, 70, 60));
    let child = window(&mut user, class, Some(parent), Rect::new(4, 5, 40, 35));
    let grandchild = window(&mut user, class, Some(child), Rect::new(2, 3, 10, 11));
    MOVES.with_borrow_mut(Vec::clear);
    user.move_window(parent, Rect::new(20, 15, 80, 65)).unwrap();
    MOVES.with_borrow(|moves| assert_eq!(&moves[1..], &[
        (grandchild, Point::new(26, 23)),
        (child, Point::new(24, 20)),
    ]));
}

#[test]
fn focus_handlers_observe_the_old_and_new_owner_in_oem_order() {
    let mut user = User::new(80, 50);
    let class = user.register_class(b"Focus order", Class {
        procedure: |user, message| {
            if matches!(message.id, WM_KILLFOCUS | WM_SETFOCUS) {
                assert_eq!(user.get_focus(), message.window);
                user.set_window_data(message.window.unwrap(), message.wparam).unwrap();
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let first = window(&mut user, class, None, Rect::new(0, 0, 40, 50));
    let second = window(&mut user, class, None, Rect::new(40, 0, 80, 50));
    user.set_focus(Some(first)).unwrap();
    assert_eq!(user.set_focus(Some(second)), Ok(Some(first)));
    assert_eq!(user.get_focus(), Some(second));
    assert_eq!(user.window_data(first), Ok(second.raw()));
    assert_eq!(user.window_data(second), Ok(first.raw()));
}

#[test]
fn focusing_a_child_activates_its_top_level_before_focus_gain() {
    thread_local! {
        static EVENTS: std::cell::RefCell<Vec<(u32, u32, Option<WindowHandle>, Option<WindowHandle>)>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    let mut user = User::new(80, 50);
    let class = user.register_class(b"Focus activates", Class {
        procedure: |user, message| {
            if matches!(message.id, WM_KILLFOCUS | WM_NCACTIVATE | WM_ACTIVATE | WM_SETFOCUS) {
                EVENTS.with(|events| events.borrow_mut().push((
                    message.id, message.wparam, user.get_focus(), user.get_active_window(),
                )));
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let old = window(&mut user, class, None, Rect::new(0, 0, 40, 50));
    let root = window(&mut user, class, None, Rect::new(40, 0, 80, 50));
    let child = window(&mut user, class, Some(root), Rect::new(0, 0, 20, 20));
    user.set_focus(Some(old)).unwrap();
    EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(user.set_focus(Some(child)), Ok(Some(old)));
    EVENTS.with(|events| assert_eq!(&*events.borrow(), &[
        (WM_KILLFOCUS, child.raw(), Some(old), Some(old)),
        (WM_NCACTIVATE, 0, Some(old), Some(old)),
        (WM_ACTIVATE, 0, Some(old), Some(old)),
        (WM_NCACTIVATE, 1, Some(child), Some(root)),
        (WM_ACTIVATE, 1, Some(child), Some(root)),
        (WM_SETFOCUS, old.raw(), Some(child), Some(root)),
    ]));
    assert_eq!(user.get_focus(), Some(child));
    assert_eq!(user.get_active_window(), Some(root));
    user.set_focus(None).unwrap();
    assert_eq!(user.get_active_window(), Some(root));
}

#[test]
fn non_client_veto_keeps_activation_while_keyboard_focus_changes() {
    let mut user = User::new(80, 50);
    let class = user.register_class(b"Activation veto", Class {
        procedure: |user, message| match message.id {
            WM_NCACTIVATE if message.wparam == 0 => 0,
            WM_ACTIVATE if message.wparam == 0 => panic!("vetoed deactivation"),
            _ => user.def_window_proc(message),
        },
    }).unwrap();
    let previous = window(&mut user, class, None, Rect::new(0, 0, 40, 50));
    let next = window(&mut user, class, None, Rect::new(40, 0, 80, 50));
    user.set_focus(Some(previous)).unwrap();
    assert_eq!(user.set_focus(Some(next)), Ok(Some(previous)));
    assert_eq!(user.get_active_window(), Some(previous));
    assert_eq!(user.get_focus(), Some(next));
}

#[test]
fn explicit_activation_changes_owner_between_the_two_windows_notifications() {
    thread_local! {
        static EVENTS: std::cell::RefCell<Vec<(u32, u32, i32)>> = const {
            std::cell::RefCell::new(Vec::new())
        };
    }
    let mut user = User::new(80, 50);
    let class = user.register_class(b"Explicit activation order", Class {
        procedure: |user, message| {
            if matches!(message.id, WM_NCACTIVATE | WM_ACTIVATE) {
                assert_eq!(user.get_active_window(), message.window);
                EVENTS.with(|events| events.borrow_mut().push((message.id, message.wparam, message.lparam)));
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let old = window(&mut user, class, None, Rect::new(0, 0, 40, 50));
    let next = window(&mut user, class, None, Rect::new(40, 0, 80, 50));
    user.set_active_window(Some(old)).unwrap();
    EVENTS.with(|events| events.borrow_mut().clear());
    assert_eq!(user.set_active_window(Some(next)), Ok(Some(old)));
    EVENTS.with(|events| assert_eq!(&*events.borrow(), &[
        (WM_NCACTIVATE, 0, next.raw() as i32), (WM_ACTIVATE, 0, next.raw() as i32),
        (WM_NCACTIVATE, 1, old.raw() as i32), (WM_ACTIVATE, 1, old.raw() as i32),
    ]));
}

#[test]
fn set_active_window_returns_the_previous_window_when_deactivation_is_vetoed() {
    let mut user = User::new(80, 50);
    let class = user.register_class(b"Explicit activation veto", Class {
        procedure: |user, message| {
            if message.id == WM_NCACTIVATE && message.wparam == 0 {
                assert_eq!(user.get_active_window(), message.window);
                user.set_window_data(message.window.unwrap(), message.lparam as u32).unwrap();
                return 0;
            }
            if message.id == WM_ACTIVATE && message.wparam == 0 {
                panic!("vetoed deactivation");
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let old = window(&mut user, class, None, Rect::new(0, 0, 40, 50));
    let next = window(&mut user, class, None, Rect::new(40, 0, 80, 50));
    user.set_active_window(Some(old)).unwrap();
    assert_eq!(user.set_active_window(Some(next)), Ok(Some(old)));
    assert_eq!(user.get_active_window(), Some(old));
    assert_eq!(user.window_data(old), Ok(next.raw()));
}

#[test]
fn hiding_an_active_window_overrides_its_non_client_veto() {
    let mut user = User::new(80, 50);
    let class = user.register_class(b"Forced deactivation", Class {
        procedure: |user, message| {
            if message.wparam == 0 && matches!(message.id, WM_NCACTIVATE | WM_ACTIVATE) {
                let window = message.window.unwrap();
                assert_eq!(user.get_active_window(), Some(window));
                let count = user.window_data(window).unwrap();
                assert_eq!(message.id, if count == 0 { WM_NCACTIVATE } else { WM_ACTIVATE });
                user.set_window_data(window, count + 1).unwrap();
                return 0;
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let target = window(&mut user, class, None, Rect::new(0, 0, 40, 50));
    user.set_active_window(Some(target)).unwrap();
    user.show_window(target, false).unwrap();
    assert_eq!(user.get_active_window(), None);
    assert_eq!(user.window_data(target), Ok(2));
}

#[test]
fn hiding_a_popup_prefers_the_last_active_window_then_its_owner() {
    for previous_state in ["visible", "hidden", "destroyed"] {
        let mut user = User::new(80, 50);
        let class = class(&mut user);
        let owner = window(&mut user, class, None, Rect::new(0, 0, 30, 30));
        let previous = window(&mut user, class, None, Rect::new(30, 0, 60, 30));
        let popup = user.create_popup_window(WindowSpec {
            class, parent: None, rect: Rect::new(10, 10, 40, 40), title: b"Popup", visible: true,
        }, Some(owner)).unwrap();
        user.set_focus(Some(previous)).unwrap();
        user.set_active_window(Some(popup)).unwrap();
        match previous_state {
            "hidden" => { user.show_window(previous, false).unwrap(); }
            "destroyed" => { user.destroy_window(previous).unwrap(); }
            _ => {}
        }
        user.show_window(popup, false).unwrap();
        let expected = if previous_state == "visible" { previous } else { owner };
        assert_eq!(user.get_active_window(), Some(expected), "{previous_state}");
    }
}

#[test]
fn hiding_the_first_active_window_searches_the_other_top_level_windows() {
    let mut user = User::new(120, 80);
    let class = class(&mut user);
    let spec = WindowSpec { class, parent: None, rect: Rect::new(0, 0, 40, 30), title: b"", visible: true };
    let back = user.create_window_with_styles(spec, WS_CAPTION).unwrap();
    let front = user.create_window_with_styles(spec, WS_DLGFRAME).unwrap();
    let disabled = user.create_window_with_styles(spec, WS_CAPTION).unwrap();
    user.enable_window(disabled, false).unwrap();
    let owner = user.create_window(spec).unwrap();
    let popup = user.create_popup_window(spec, Some(owner)).unwrap();
    let style = user.get_window_long(popup, GWL_STYLE).unwrap();
    user.set_window_long(popup, GWL_STYLE, style | WS_CAPTION).unwrap();
    let active = user.create_window(spec).unwrap();
    user.set_active_window(Some(active)).unwrap();

    for (hide, expected) in [(active, Some(front)), (front, Some(back)), (back, None)] {
        user.show_window(hide, false).unwrap();
        assert_eq!(user.get_active_window(), expected);
    }
}

#[test]
fn destroying_the_first_active_window_searches_from_its_place_in_enumeration() {
    for active_index in 0..3 {
        let mut user = User::new(120, 80);
        let class = class(&mut user);
        let windows = [0, 40, 80].map(|x| user.create_window_with_styles(WindowSpec {
            class, parent: None, rect: Rect::new(x, 0, x + 40, 30), title: b"", visible: true,
        }, WS_CAPTION).unwrap());
        user.set_active_window(Some(windows[active_index])).unwrap();
        user.destroy_window(windows[active_index]).unwrap();
        // Enumeration visits the three windows from front to back.
        assert_eq!(user.get_active_window(), Some(windows[(active_index + 2) % 3]));
    }
}

#[test]
fn destroying_an_active_popup_searches_its_siblings_then_its_owners_siblings() {
    for nested_peer in [false, true] {
        let mut user = User::new(120, 80);
        let class = class(&mut user);
        let spec = WindowSpec {
            class, parent: None, rect: Rect::new(0, 0, 60, 40), title: b"", visible: true,
        };
        let root = user.create_window_with_styles(spec, WS_CAPTION).unwrap();
        let outer_peer = user.create_popup_window(spec, Some(root)).unwrap();
        let owner = user.create_popup_window(spec, Some(root)).unwrap();
        let inner_peer = nested_peer.then(|| user.create_popup_window(spec, Some(owner)).unwrap());
        let disabled = user.create_popup_window(spec, Some(owner)).unwrap();
        user.enable_window(disabled, false).unwrap();
        let active = user.create_popup_window(spec, Some(owner)).unwrap();
        user.set_active_window(Some(active)).unwrap();
        user.destroy_window(active).unwrap();
        assert_eq!(user.get_active_window(), Some(inner_peer.unwrap_or(outer_peer)));
    }
}

#[test]
fn activation_handler_can_redirect_focus_without_a_stale_gain_notification() {
    let mut user = User::new(80, 50);
    let class = user.register_class(b"Redirect focus", Class {
        procedure: |user, message| {
            if message.id == WM_ACTIVATE && message.wparam != 0 {
                assert_eq!(user.set_focus(None), Ok(message.window));
            } else if message.id == WM_SETFOCUS {
                panic!("superseded focus gain");
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let target = window(&mut user, class, None, Rect::new(0, 0, 40, 50));
    assert_eq!(user.set_focus(Some(target)), Ok(None));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_active_window(), Some(target));
}

#[test]
fn a_nested_focus_change_can_supersede_the_pending_change() {
    let mut user = User::new(80, 50);
    let class = user.register_class(b"Reentrant focus", Class {
        procedure: |user, message| {
            if message.id == WM_KILLFOCUS {
                let window = message.window.unwrap();
                assert_eq!(user.get_focus(), Some(window));
                assert_eq!(user.window_data(window), Ok(0));
                user.set_window_data(window, 1).unwrap();
                assert_eq!(user.set_focus(None), Ok(Some(window)));
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let first = window(&mut user, class, None, Rect::new(0, 0, 40, 50));
    let second = window(&mut user, class, None, Rect::new(40, 0, 80, 50));
    user.set_focus(Some(first)).unwrap();
    assert_eq!(user.set_focus(Some(second)), Ok(Some(first)));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.window_data(first), Ok(1));
}

#[test]
fn default_window_accepts_session_end_and_leaves_teardown_to_the_session() {
    let mut user = User::new(80, 50);
    let class = class(&mut user);
    let target = window(&mut user, class, None, Rect::new(0, 0, 80, 50));
    assert_eq!(user.send_message(target, WM_QUERYENDSESSION, 2, 0), Ok(1));
    for ending in [0, 1] {
        assert_eq!(user.send_message(target, WM_ENDSESSION, ending, 0), Ok(0));
        assert!(user.is_window(target));
    }
}

#[test]
fn get_message_checks_matching_task_posts_before_device_input() {
    let mut user = User::new(80, 50);
    let class = class(&mut user);
    let target = window(&mut user, class, None, Rect::new(0, 0, 80, 50));
    user.set_focus(Some(target)).unwrap();
    user.post_key(b'A' as u32, true).unwrap();
    user.receive_posted_message(None, WM_USER, 19, 0, 8).unwrap();
    let all = MessageFilter::default();
    let input = MessageFilter { window: Some(target), range: Some((WM_KEYDOWN, WM_KEYUP)) };
    assert_eq!(user.get_message(all, |_| Ok::<_, Error>(false)).unwrap().unwrap().id, WM_USER);
    assert_eq!(user.get_message_time(), 8);

    user.post_message(Message::application(WM_USER, 20, 0)).unwrap();
    user.post_quit_message(-3);
    assert_eq!(user.peek_message(input, true).unwrap().id, WM_KEYDOWN);
    user.post_key(b'A' as u32, false).unwrap();
    assert_eq!(user.peek_message(all, true).unwrap().wparam, 20);
    assert_eq!(user.peek_message(input, true).unwrap().id, WM_QUIT);
    assert_eq!(user.peek_message(input, true).unwrap().id, WM_KEYUP);
}

fn window(
    user: &mut User,
    class: ClassHandle,
    parent: Option<WindowHandle>,
    rect: Rect,
) -> WindowHandle {
    user.create_window(WindowSpec {
        class,
        parent,
        rect,
        title: b"Test",
        visible: true,
    })
    .unwrap()
}

fn class(user: &mut User) -> ClassHandle {
    user.register_class(
        b"Example",
        Class {
            procedure: |user, message| match message.id {
                WM_USER => user
                    .set_window_data(message.window.unwrap(), message.wparam)
                    .unwrap() as i32,
                _ => user.def_window_proc(message),
            },
        },
    )
    .unwrap()
}

#[test]
fn conversion_popup_uses_the_registered_class_and_requested_screen_band() {
    let mut user = User::new(72_000, 55_000);
    let ordinary_class = class(&mut user);
    let ordinary = window(&mut user, ordinary_class, None, Rect::new(0, 0, 30, 30));
    user.set_active_window(Some(ordinary)).unwrap();
    let converter_class = user.register_class(b"Converter", Class {
        procedure: |user, message| {
            if matches!(message.id, WM_NCCREATE | WM_CREATE) {
                let context = user.window_creation(message.window.unwrap()).unwrap();
                assert!(context.popup);
                assert!(!context.spec.visible);
                assert_eq!(context.spec.title, b"");
                assert_eq!(context.parameter, 0x8123_4567);
                assert_eq!(user.get_window_long(message.window.unwrap(), GWL_STYLE), Ok(0x8088_0000));
            }
            user.def_window_proc(message)
        },
    }).unwrap();
    let converter = user.create_convert_window(converter_class, 0x8123_4567).unwrap();
    assert_eq!(user.get_window_rect(converter), Ok(Rect::new(0, 55_000, 72_000, 55_000)));
    assert!(user.get_client_rect(converter).unwrap().is_empty());
    user.show_convert_window(converter, 4).unwrap();
    assert_eq!(user.window_from_point(Point::new(500, 54_999)), Some(WindowHandle::DESKTOP));
    user.show_convert_window(converter, 0).unwrap();
    user.set_convert_window_height(3).unwrap();
    assert_eq!(user.get_window_rect(converter), Ok(Rect::new(0, 54_997, 72_000, 55_014)));
    user.set_convert_window_height(40_000).unwrap();
    assert_eq!(user.get_window_rect(converter), Ok(Rect::new(0, 15_000, 72_000, 55_000)));
    assert!(!user.is_window_visible(converter));
    user.show_convert_window(ordinary, 0).unwrap();
    assert!(user.is_window_visible(ordinary));
    user.show_convert_window(converter, 4).unwrap();
    assert!(user.is_window_visible(converter));
    assert_eq!(user.get_active_window(), Some(ordinary));
    user.show_convert_window(converter, 1).unwrap();
    assert_eq!(user.get_active_window(), Some(ordinary));
    user.set_convert_window_height(2_000).unwrap();
    assert_eq!(user.get_window_rect(converter), Ok(Rect::new(0, 53_000, 72_000, 55_000)));
    assert_eq!(user.set_convert_window_height(-1), Err(Error::InvalidParameter));
    assert_eq!(user.get_window_rect(converter), Ok(Rect::new(0, 53_000, 72_000, 55_000)));
    user.show_convert_window(converter, 0).unwrap();
    assert!(!user.is_window_visible(converter));
    user.destroy_window(converter).unwrap();
    assert_eq!(user.show_convert_window(converter, 4), Err(Error::InvalidWindow));
    user.set_convert_window_height(20).unwrap();
    let replacement = user.create_convert_window(converter_class, 0x8123_4567).unwrap();
    assert_eq!(user.get_window_rect(replacement), Ok(Rect::new(0, 54_980, 72_000, 55_000)));
    assert_eq!(user.create_popup_window(WindowSpec {
        class: ordinary_class, parent: None,
        rect: Rect::new(0, 55_000, 72_000, 55_000), title: b"", visible: false,
    }, None), Err(Error::InvalidParameter));
}

#[test]
fn moving_a_conversion_popup_applies_the_hercules_minimum_after_placement() {
    let mut user = User::new(60, 55);
    let class = class(&mut user);
    let converter = user.create_convert_window(class, 0).unwrap();
    assert_eq!(user.get_window_rect(converter), Ok(Rect::new(0, 55, 60, 55)));
    user.set_convert_window_height(0).unwrap();
    assert_eq!(user.get_window_rect(converter), Ok(Rect::new(0, 55, 78, 72)));
    user.set_convert_window_height(16).unwrap();
    assert_eq!(user.get_window_rect(converter), Ok(Rect::new(0, 39, 78, 56)));
}

#[test]
fn get_and_peek_use_oem_open_ended_and_reversed_message_bounds() {
    let mut user = User::new(80, 60);
    let class = class(&mut user);
    let target = window(&mut user, class, None, Rect::new(0, 0, 30, 30));
    user.validate_rect(target, None).unwrap();
    let low = WM_USER + 2;
    let high = WM_USER + 6;
    for id in [low, high, high - 1, high + 1, low - 1, 0, 0x1234_5678] {
        user.post_message(Message::window(target, id, 0, 0)).unwrap();
    }
    let reversed = MessageFilter::from_oem_bounds(Some(target), high, low);
    assert_eq!(user.peek_message(reversed, false).unwrap().id, high + 1);
    let next = user.get_message(reversed, |_| -> Result<bool, ()> { unreachable!() }).unwrap();
    assert_eq!(next.unwrap().id, high + 1);
    assert_eq!(user.peek_message(reversed, true).unwrap().id, low - 1);

    let exact_zero = MessageFilter { window: Some(target), range: Some((0, 0)) };
    assert_eq!(user.peek_message(exact_zero, true).unwrap().id, 0);
    assert_eq!(user.peek_message(reversed, true).unwrap().id, 0x1234_5678);
    assert!(user.peek_message(reversed, false).is_none());

    let forward = MessageFilter::from_oem_bounds(Some(target), low, 0);
    for id in [low, high, high - 1] {
        let next = user.get_message(forward, |_| -> Result<bool, ()> { unreachable!() }).unwrap();
        assert_eq!(next.unwrap().id, id);
    }
    user.post_message(Message::window(target, u32::MAX, 0, 0)).unwrap();
    assert_eq!(user.peek_message(forward, true).unwrap().id, u32::MAX);
}

#[test]
fn application_filter_selects_windowless_posts_and_timers() {
    let mut user = User::new(80, 60);
    let class = class(&mut user);
    let target = window(&mut user, class, None, Rect::new(0, 0, 30, 30));
    user.post_message(Message::window(target, WM_USER, 1, 0)).unwrap();
    user.post_message(Message::application(WM_USER, 2, 0)).unwrap();
    let app = MessageFilter::application_messages(Some((WM_USER, WM_USER)));
    assert_eq!(user.peek_message(app, false).unwrap().wparam, 2);
    let message = user.get_message(app, |_| -> Result<bool, ()> { unreachable!() }).unwrap().unwrap();
    assert_eq!((message.window, message.wparam), (None, 2));
    assert!(user.peek_message(app, true).is_none());
    let desktop = MessageFilter { window: Some(WindowHandle::DESKTOP), range: app.range };
    assert_eq!(user.peek_message(desktop, true).unwrap().window, Some(target));

    let timer = user.set_timer_with_proc(None, 0, 5, None).unwrap();
    user.set_timer(target, 7, 5).unwrap();
    user.advance_time(5).unwrap();
    let app_timer = MessageFilter::application_messages(Some((WM_TIMER, WM_TIMER)));
    let message = user.peek_message(app_timer, true).unwrap();
    assert_eq!((message.window, message.wparam), (None, timer));
    assert!(user.peek_message(app_timer, true).is_none());
    let desktop = MessageFilter { window: Some(WindowHandle::DESKTOP), range: app_timer.range };
    assert_eq!(user.peek_message(desktop, true).unwrap().window, Some(target));
}

#[test]
fn stale_window_filter_stops_waiting_and_leaves_quit_available() {
    let mut user = User::new(80, 60);
    let class = class(&mut user);
    let target = window(&mut user, class, None, Rect::new(0, 0, 30, 30));
    let filter = MessageFilter::from_oem_bounds(Some(target), WM_USER, 0);
    assert_eq!(user.validate_message_filter(filter), Ok(()));
    let mut waits = 0;
    let result = user.get_message_checked(filter, |user| {
        waits += 1;
        assert_eq!(waits, 1);
        user.destroy_window(target).unwrap();
        user.post_quit_message(-31);
        Ok::<_, Error>(true)
    });
    assert_eq!(result, Err(Error::InvalidWindow));
    assert_eq!(waits, 1);
    assert_eq!(user.validate_message_filter(filter), Err(Error::InvalidWindow));
    assert_eq!(user.get_message_checked(filter, |_| -> Result<bool, Error> { unreachable!() }), Err(Error::InvalidWindow));
    assert_eq!(user.peek_message_checked(filter, true), Err(Error::InvalidWindow));
    assert_eq!(user.wait_message(|_| -> Result<bool, ()> { unreachable!() }), Ok(true));
    let quit = user.peek_message(MessageFilter::application_messages(None), true).unwrap();
    assert_eq!((quit.id, quit.wparam as i32), (WM_QUIT, -31));
}

#[test]
fn post_sys_error_uses_the_normal_queue_and_keeps_the_oem_return_value() {
    let mut user = User::new(80, 60);
    let class = class(&mut user);
    let target = window(&mut user, class, None, Rect::new(0, 0, 30, 30));
    user.advance_time(47).unwrap();
    user.set_message_queue_capacity(2).unwrap();
    user.post_message(Message::window(target, WM_USER, 1, 0)).unwrap();
    assert!(user.post_sys_error(Some(target), 0x8765_4321));
    assert!(user.post_sys_error(None, 3));
    user.post_quit_message(-9);

    let filter = MessageFilter::default();
    assert_eq!(user.peek_message(filter, true).unwrap().id, WM_USER);
    let error = user.peek_message(filter, true).unwrap();
    assert_eq!((error.window, error.id, error.wparam, error.lparam, error.time),
               (Some(target), WM_SYSTEMERROR, 0x8765_4321, 0, 47));
    let quit = user.peek_message(filter, true).unwrap();
    assert_eq!((quit.id, quit.wparam as i32), (WM_QUIT, -9));

    assert!(user.post_sys_error(None, 4));
    let app = MessageFilter::application_messages(Some((WM_SYSTEMERROR, WM_SYSTEMERROR)));
    let error = user.peek_message(app, true).unwrap();
    assert_eq!((error.window, error.wparam), (None, 4));
}

#[test]
fn init_app_registers_and_sets_the_initial_queue_limit_once() {
    thread_local! {
        static REGISTRATION_ATTEMPTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let identity = SessionWindow { process: 7, id: 11 };
    let mut user = User::new(80, 60).with_window_session(WindowSession {
        process: || Ok(7),
        acquire: |previous| {
            let attempts = REGISTRATION_ATTEMPTS.get();
            REGISTRATION_ATTEMPTS.set(attempts + 1);
            if attempts == 0 {
                return Err(Error::WindowSession(5));
            }
            Ok(previous.unwrap_or(SessionWindow { process: 7, id: 11 }))
        },
        update_focus: |_, _| Ok(None),
        capture_owner: || Ok(None),
        update_capture: |_, _| Ok(None),
        update_system_modal: |_, _| Ok(None),
        caret_position: || Ok(dcpu32_win_user::Point::default()),
        update_caret: |_, _| Ok(true),
        publish_popup_owner: |_, _| Ok(()),
        publish_window_relation: |_, _, _| Ok(()),
        read_parent_client: |_, _| Err(Error::Unsupported),
        notify_popup_owner_visibility: |_, _| Ok(()),
        publish_structural_parent: |_, _| Ok(()),
        raise_child: |_| Ok(()),
        publish_client_bounds: |_| Ok(()),
        publish_child_pointer_bounds: |_| Ok(()),
        update_property_atom: |_, _, _| Ok(()),
        publish_classes: |_| Ok(0),
        publish_top_level: |_| Ok(()),
        send_size_box_command: |_, _, _, _, _| Err(Error::Unsupported),
        send_broadcast: |_, _, _, _| Err(Error::Unsupported),
        prepare_release: |_, _, _| Ok(()),
        release: |_, _| Ok(()),
    });
    for value in 0..9 {
        user.post_message(Message::application(WM_USER, value, 0)).unwrap();
    }
    assert_eq!(user.init_app(), Err(Error::Capacity));
    assert_eq!(REGISTRATION_ATTEMPTS.get(), 0);
    let posts = MessageFilter::application_messages(Some((WM_USER, WM_USER)));
    assert_eq!(user.peek_message(posts, true).unwrap().wparam, 0);
    let slots = user.available_message_slots();
    assert_eq!(user.init_app(), Err(Error::WindowSession(5)));
    assert_eq!(user.available_message_slots(), slots);
    user.init_app().unwrap();
    assert_eq!(user.available_message_slots(), 0);
    assert_eq!(user.session_window(WindowHandle::DESKTOP), Ok(identity));

    user.set_message_queue_capacity(12).unwrap();
    user.init_app().unwrap();
    assert_eq!(user.available_message_slots(), 4);
    for value in 1..9 {
        assert_eq!(user.peek_message(posts, true).unwrap().wparam, value);
    }
    assert!(user.peek_message(posts, true).is_none());
}

#[test]
fn task_window_teardown_releases_other_windows_when_one_release_fails() {
    thread_local! {
        static NEXT_ID: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
        static REJECTED_ID: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }
    let mut user = User::new(180, 90).with_window_session(WindowSession {
        process: || Ok(1),
        acquire: |previous| Ok(previous.unwrap_or_else(|| {
            let id = NEXT_ID.get();
            NEXT_ID.set(id + 1);
            SessionWindow { id, process: 1 }
        })),
        update_focus: |_, _| Ok(None),
        capture_owner: || Ok(None),
        update_capture: |_, _| Ok(None),
        update_system_modal: |_, _| Ok(None),
        caret_position: || Ok(dcpu32_win_user::Point::default()),
        update_caret: |_, _| Ok(true),
        publish_popup_owner: |_, _| Ok(()),
        publish_window_relation: |_, _, _| Ok(()),
        read_parent_client: |_, _| Err(Error::Unsupported),
        notify_popup_owner_visibility: |_, _| Ok(()),
        publish_structural_parent: |_, _| Ok(()),
        raise_child: |_| Ok(()),
        publish_client_bounds: |_| Ok(()),
        publish_child_pointer_bounds: |_| Ok(()),
        update_property_atom: |_, _, _| Ok(()),
        publish_classes: |_| Ok(0),
        publish_top_level: |_| Ok(()),
        send_size_box_command: |_, _, _, _, _| Err(Error::Unsupported),
        send_broadcast: |_, _, _, _| Err(Error::Unsupported),
        prepare_release: |_, _, _| Ok(()),
        release: |release, identity| {
            if identity.id == REJECTED_ID.get() {
                return Err(Error::WindowSession(5));
            }
            if let Some(release) = release {
                release.commit();
            }
            Ok(())
        },
    });
    let class = class(&mut user);
    let surviving = window(&mut user, class, None, Rect::new(90, 0, 170, 45));
    let owner = window(&mut user, class, None, Rect::new(0, 0, 80, 45));
    let child = window(&mut user, class, Some(owner), Rect::new(1, 1, 25, 30));
    let popup = user.create_popup_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(30, 30, 75, 65),
        title: b"Owned",
        visible: true,
    }, Some(owner)).unwrap();
    user.post_message(Message::window(child, WM_USER, 4, 0)).unwrap();
    user.set_focus(Some(child)).unwrap();
    user.set_capture(child).unwrap();
    REJECTED_ID.set(user.session_window(surviving).unwrap().id);
    user.bring_window_to_top(surviving).unwrap();

    assert_eq!(user.destroy_task_windows(), Err(Error::WindowSession(5)));
    assert!(user.is_window(surviving));
    assert!([owner, child, popup].iter().all(|&window| !user.is_window(window)));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_capture(), None);
    assert!(user.peek_message(MessageFilter::from_oem_bounds(None, WM_USER, 0), true).is_none());

    let child = window(&mut user, class, Some(surviving), Rect::new(1, 1, 25, 30));
    user.set_window_procedure_on_display(child, Some(|_, _, _, _| -17)).unwrap();
    assert_eq!(user.terminate_task_windows(), Err(Error::WindowSession(5)));
    assert!(user.is_window(child));
    assert_eq!(user.send_message(child, WM_USER, 19, 0), Ok(0));
    assert_eq!(user.window_data(child), Ok(0));
    let mut pixels = vec![0; 180 * 90];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(180, 90, &mut pixels).unwrap();
    let display = gdi.create_dc(dcpu32_gdi::DeviceProfile::MemoryRgb, bitmap).unwrap();
    let message = Message::window(child, WM_USER, 19, 0);
    assert_eq!(user.dispatch_message_on_display(message, &mut gdi, display), Ok(0));

    REJECTED_ID.set(0);
    user.terminate_task_windows().unwrap();
    assert!(!user.is_window(surviving));
    assert!(!user.is_window(child));
    assert!(user.is_window(WindowHandle::DESKTOP));
}

#[test]
fn system_and_application_timers_keep_separate_namespaces() {
    let mut user = User::new(100, 100);
    let class = class(&mut user);
    let window = window(&mut user, class, None, Rect::new(0, 0, 60, 80));
    const ID: u32 = 0x8765_4321;
    user.set_timer(window, ID, 5).unwrap();
    assert_eq!(
        user.set_system_timer(
            Some(window),
            ID,
            3,
            Some(|user, message| {
                assert_eq!(
                    (message.id, message.wparam, message.time),
                    (WM_SYSTIMER, ID, 23)
                );
                assert_eq!(
                    user.kill_system_timer(message.window, message.wparam),
                    Ok(true)
                );
                19
            }),
        ),
        Ok(ID)
    );
    assert_eq!(user.next_timer_timeout(), Some(3));
    user.advance_time(23).unwrap();
    let filter = |id| MessageFilter {
        window: Some(window),
        range: Some((id, id)),
    };
    user.set_windows_hook(WH_CALLWNDPROC, Some(|_, message, _| {
        assert_ne!(message.id, WM_SYSTIMER);
        false
    })).unwrap();
    let system = user.peek_message(filter(WM_SYSTIMER), false).unwrap();
    assert_eq!(user.peek_message(filter(WM_SYSTIMER), true), Some(system));
    assert_eq!(user.dispatch_message(system), Ok(19));
    assert_eq!(user.peek_message(filter(WM_SYSTIMER), true), None);
    let app = user.peek_message(filter(WM_TIMER), true).unwrap();
    assert_eq!((app.wparam, app.time, app.timer_proc), (ID, 23, None));
    assert_eq!(user.peek_message(filter(WM_TIMER), true), None);
    assert_eq!(user.next_timer_timeout(), Some(2));
    assert_eq!(user.dispatch_message(app), Ok(0));
    assert_eq!(user.kill_timer(window, ID), Ok(true));
    assert_eq!(user.next_timer_timeout(), None);
}

#[test]
fn oem_timers_round_to_ticks_and_share_the_hardware_phase() {
    let mut user = User::new_with_oem_timing(100, 100);
    assert_eq!(user.get_timer_resolution(), 54_925);
    user.advance_monotonic_time(50_000).unwrap();
    let app = user.set_timer_with_proc(None, 0, 82, None).unwrap();
    let system = user.set_system_timer(None, 0, 83, None).unwrap();
    let filter = |id| MessageFilter { window: None, range: Some((id, id)) };

    assert_eq!(user.next_timer_timeout(), Some(5));
    user.advance_monotonic_time(54_924).unwrap();
    assert_eq!(user.next_timer_timeout(), Some(1));
    assert_eq!(user.peek_message(MessageFilter::default(), true), None);
    user.timer_tick().unwrap();
    assert_eq!(user.peek_message(filter(WM_TIMER), true).unwrap().wparam, app);
    assert_eq!(user.peek_message(filter(WM_SYSTIMER), true), None);

    user.advance_monotonic_time(109_849).unwrap();
    assert_eq!(user.peek_message(MessageFilter::default(), true), None);
    user.advance_monotonic_time(329_551).unwrap();
    assert_eq!(user.peek_message(filter(WM_TIMER), true).unwrap().wparam, app);
    assert_eq!(user.peek_message(filter(WM_SYSTIMER), true).unwrap().wparam, system);
    assert_eq!(user.peek_message(MessageFilter::default(), true), None);
    assert_eq!(user.next_timer_timeout(), Some(55));
}

#[test]
fn oem_ticks_cross_the_wrapping_millisecond_boundary() {
    let mut user = User::new_with_oem_timing(100, 100);
    let wrap_us = (u64::from(u32::MAX) + 1) * 1_000;
    let first_edge_after_wrap = (wrap_us / 54_925 + 1) * 54_925;
    let arm_us = first_edge_after_wrap - 54_925;
    user.receive_session_timer_clock(arm_us, arm_us).unwrap();
    let id = user.set_system_timer(None, 0, 0, None).unwrap();
    user.advance_monotonic_time(wrap_us).unwrap();
    assert_eq!(user.get_tick_count(), 0);
    user.advance_monotonic_time(first_edge_after_wrap - 1).unwrap();
    assert_eq!(user.peek_message(MessageFilter::default(), false), None);
    user.advance_monotonic_time(first_edge_after_wrap).unwrap();
    assert_eq!(user.get_tick_count(), 1);
    let event = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!((event.id, event.wparam), (WM_SYSTIMER, id));
    assert_eq!(event.time, (first_edge_after_wrap / 1_000) as u32);
}

#[test]
fn oem_current_time_uses_only_the_low_word_of_the_session_ticks() {
    let mut user = User::new_with_oem_timing(100, 100);
    let quantum = u64::from(user.get_timer_resolution());
    let origin = 4 * quantum + 200;
    let edge = 4 * quantum;
    user.receive_session_timer_clock(origin, origin).unwrap();
    assert_eq!(user.get_tick_count(), 0);
    user.advance_monotonic_time(edge + 65_535 * quantum).unwrap();
    assert_eq!((*user.tick_counter(), user.get_oem_current_time()), (65_535, 65_535 * 55));
    user.timer_tick().unwrap();
    assert_eq!((*user.tick_counter(), user.get_oem_current_time()), (65_536, 0));
    user.timer_tick().unwrap();
    assert_eq!((*user.tick_counter(), user.get_oem_current_time()), (65_537, 55));
}

#[test]
fn oem_tick_count_wraps_after_all_32_bits() {
    let mut user = User::new_with_oem_timing(100, 100);
    let quantum = u64::from(user.get_timer_resolution());
    let origin = 4 * quantum;
    let now = origin + u64::from(u32::MAX) * quantum;
    user.receive_session_timer_clock(origin, now).unwrap();
    assert_eq!(user.get_tick_count(), u32::MAX);
    user.timer_tick().unwrap();
    assert_eq!(user.get_tick_count(), 0);
}

#[test]
fn oem_get_message_time_uses_the_captured_tick_and_wraps_at_the_low_word() {
    let mut user = User::new_with_oem_timing(80, 60);
    let quantum = u64::from(user.get_timer_resolution());
    let origin = 4 * quantum;
    let edge = origin + 65_536 * quantum;
    user.receive_session_timer_clock(origin, edge).unwrap();
    for (timestamp, expected) in [(edge - 1, 65_535 * 55), (edge, 0)] {
        user.receive_posted_message_at(None, WM_USER, 0, 0, timestamp).unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.time_us, timestamp);
        assert_eq!(message.time, (timestamp / 1_000) as u32);
        assert_eq!(user.get_message_time(), expected);
    }
    let fractional_edge = edge + quantum;
    for (timestamp, expected) in [(fractional_edge - 1, 0), (fractional_edge, 55)] {
        user.receive_posted_message_at(None, WM_USER, 0, 0, timestamp).unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.time, (fractional_edge / 1_000) as u32);
        assert_eq!(user.get_message_time(), expected);
    }
}

#[test]
fn windowless_timer_carries_its_procedure_after_removal() {
    let mut user = User::new(100, 100);
    let interval = 0x1_0000;
    let id = user
        .set_timer_with_proc(
            None,
            0,
            interval,
            Some(|_, message| {
                assert_eq!(
                    (message.window, message.id, message.time),
                    (None, WM_TIMER, 0x1_0000)
                );
                42
            }),
        )
        .unwrap();
    assert!(id > 0);
    assert_eq!(user.get_timer_resolution(), 1_000);
    assert_eq!(user.next_timer_timeout(), Some(interval));
    assert_eq!(
        user.wait_message(|user| user.advance_time(interval).map(|()| true)),
        Ok(true)
    );
    assert_eq!(
        user.peek_message(
            MessageFilter {
                window: Some(WindowHandle::DESKTOP),
                range: None
            },
            true
        ),
        None
    );
    let message = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(message.wparam, id);
    assert_eq!(user.kill_timer_for(None, id), Ok(true));
    assert_eq!(user.dispatch_message(message), Ok(42));
}

#[test]
fn application_timer_capacity_leaves_two_system_slots() {
    let mut user = User::new(100, 100);
    for id in 1..=16 {
        assert_eq!(user.set_timer_with_proc(None, 0, 10, None), Ok(id));
    }
    assert_eq!(
        user.set_timer_with_proc(None, 0, 1, None),
        Err(Error::Capacity)
    );
    assert_eq!(user.set_system_timer(None, 0, 0, None), Ok(17));
    assert_eq!(user.set_system_timer(None, 0, 2, None), Ok(18));
    assert_eq!(
        user.set_system_timer(None, 0, 1, None),
        Err(Error::Capacity)
    );
    assert_eq!(user.next_timer_timeout(), Some(1));
    user.advance_time(1).unwrap();
    assert_eq!(user.kill_system_timer(None, 17), Ok(true));
    assert_eq!(user.peek_message(MessageFilter::default(), true), None);
    assert_eq!(
        user.set_timer_with_proc(None, 0, 1, None),
        Err(Error::Capacity)
    );
    assert_eq!(user.set_system_timer(None, 0, 1, None), Ok(17));
}

#[test]
fn queued_and_synchronous_dispatch_keep_their_order_and_destruction_drops_old_messages() {
    let mut user = User::new(100, 100);
    let class = class(&mut user);
    assert_eq!(user.find_class(b"EXAMPLE"), Some(class));
    let parent = window(&mut user, class, None, Rect::new(0, 0, 60, 80));
    let child = window(&mut user, class, Some(parent), Rect::new(4, 5, 40, 50));
    assert_eq!(user.get_parent(child), Ok(Some(parent)));
    assert_eq!(user.get_class_name(child), Ok(&b"Example"[..]));
    user.post_message(Message::window(parent, WM_USER, 10, 0))
        .unwrap();
    user.post_message(Message::window(child, WM_USER, 20, 0))
        .unwrap();
    assert_eq!(user.send_message(child, WM_USER, 30, 0), Ok(0));

    let filter = MessageFilter {
        window: Some(parent),
        range: Some((WM_USER, WM_USER)),
    };
    let first = user.peek_message(filter, false).unwrap();
    assert_eq!(first.window, Some(parent));
    assert_eq!(user.peek_message(filter, true), Some(first));
    assert_eq!(user.dispatch_message(first), Ok(0));
    let second = user.peek_message(filter, true).unwrap();
    assert_eq!(second.window, Some(child));
    assert_eq!(user.dispatch_message(second), Ok(30));
    assert_eq!(user.window_data(child), Ok(20));

    user.post_message(Message::window(child, WM_USER, 40, 0))
        .unwrap();
    user.set_timer(child, 1, 10).unwrap();
    user.set_focus(Some(child)).unwrap();
    user.set_capture(child).unwrap();
    user.destroy_window(parent).unwrap();
    assert!(!user.is_window(child));
    assert_eq!(user.get_focus(), None);
    assert_eq!(user.get_capture(), None);
    user.advance_time(10).unwrap();
    assert_eq!(user.peek_message(filter, true), None);
    user.post_quit_message(-7);
    let quit = user.peek_message(filter, true).unwrap();
    assert_eq!((quit.id, quit.wparam as i32), (WM_QUIT, -7));
    assert_eq!(
        user.send_message(child, WM_USER, 0, 0),
        Err(Error::InvalidWindow)
    );
}

#[test]
fn input_coordinates_focus_and_timer_wraparound_remain_32_bit() {
    let mut user = User::new(160_000, 160_000);
    let class = class(&mut user);
    let window = window(
        &mut user,
        class,
        None,
        Rect::new(50_000, 60_000, 120_000, 140_000),
    );
    user.set_focus(Some(window)).unwrap();
    user.post_key(4, true).unwrap();
    let filter = MessageFilter {
        window: Some(window),
        range: Some((WM_KEYDOWN, WM_CHAR)),
    };
    let original = user.peek_message(filter, true).unwrap();
    assert!(user
        .translate_message(&original, |key, _| (key == 4).then_some('Ω'))
        .unwrap());
    assert_eq!(original.id, WM_KEYDOWN);
    let translated = user.peek_message(filter, true).unwrap();
    assert_eq!((translated.id, translated.wparam), (WM_CHAR, 'Ω' as u32));
    user.post_mouse(WM_MOUSEMOVE, Point::new(110_000, 125_000), 0)
        .unwrap();
    let mouse = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(mouse.window, Some(window));
    assert_eq!(mouse.screen_point, Point::new(110_000, 125_000));
    assert_eq!(mouse.client_point, Point::new(60_000, 65_000));

    user.advance_time(0x7fff_ffff).unwrap();
    user.advance_time(0xffff_fffe).unwrap();
    user.set_timer(window, 9, 5).unwrap();
    let timer_filter = MessageFilter {
        window: Some(window),
        range: Some((WM_TIMER, WM_TIMER)),
    };
    user.advance_time(2).unwrap();
    assert_eq!(user.peek_message(timer_filter, true), None);
    user.advance_time(43).unwrap();
    assert_eq!(user.peek_message(timer_filter, true).unwrap().wparam, 9);
    assert_eq!(user.peek_message(timer_filter, true), None);
    user.advance_time(48).unwrap();
    assert_eq!(user.peek_message(timer_filter, false).unwrap().time, 48);
    assert!(user.kill_timer(window, 9).unwrap());
    assert_eq!(user.peek_message(timer_filter, true), None);
}

#[test]
fn waiting_leaves_the_message_and_previous_read_metadata_intact() {
    let mut user = User::new(100, 100);
    let filter = MessageFilter::default();
    let mut wakeups = 0;
    assert_eq!(user.get_message_time(), 0);
    assert_eq!(user.get_message_pos(), Point::default());
    assert_eq!(
        user.wait_message(|user| {
            wakeups += 1;
            user.advance_time(10 * wakeups)?;
            if wakeups == 2 {
                user.post_mouse(WM_MOUSEMOVE, Point::new(-70_000, 90_000), 0)?;
                user.post_message(Message::application(WM_USER, 1, 0))?;
            }
            Ok::<_, Error>(true)
        }),
        Ok(true)
    );
    assert_eq!(wakeups, 2);
    assert_eq!(user.get_message_time(), 0);
    assert_eq!(user.get_message_pos(), Point::default());
    assert_eq!(user.wait_message::<Error>(|_| unreachable!()), Ok(true));

    user.advance_time(25).unwrap();
    user.post_mouse(WM_MOUSEMOVE, Point::new(90_000, -80_000), 0)
        .unwrap();
    let first = user.peek_message(filter, false).unwrap();
    assert_eq!(user.get_message_time(), 20);
    assert_eq!(user.get_message_pos(), Point::new(-70_000, 90_000));
    assert_eq!(user.get_cursor_pos(), Point::new(90_000, -80_000));
    assert_eq!(user.get_tick_count(), 25);
    assert_eq!(user.wait_message::<Error>(|_| Ok(false)), Ok(false));
    assert_eq!(
        user.wait_message(|user| {
            user.post_message(Message::application(WM_USER, 2, 0))?;
            Ok::<_, Error>(true)
        }),
        Ok(true)
    );
    assert_eq!(user.get_message_pos(), first.screen_point);
    assert_eq!(user.peek_message(filter, true), Some(first));
    assert_eq!(user.peek_message(filter, true).unwrap().wparam, 2);
    assert_eq!(user.wait_message::<Error>(|_| Ok(false)), Ok(false));
    assert_eq!(
        user.wait_message(|_| Err(Error::Capacity)),
        Err(Error::Capacity)
    );
    assert!(user.peek_message(filter, false).is_none());
    assert_eq!(user.get_message_time(), 25);
    assert_eq!(user.get_message_pos(), Point::new(90_000, -80_000));
}

#[test]
fn timer_and_quit_use_the_same_wrapping_clock_as_normal_messages() {
    let mut user = User::new(100, 100);
    let class = class(&mut user);
    let window = window(&mut user, class, None, Rect::new(5, 5, 75, 85));
    for handle in [WindowHandle::DESKTOP, window] {
        user.validate_rect(handle, None).unwrap();
    }
    user.advance_time(0x7fff_ffff).unwrap();
    user.advance_time(0xffff_fffe).unwrap();
    user.set_timer(window, 9, 5).unwrap();
    assert_eq!(
        user.wait_message(|user| user.advance_time(3).map(|()| true)),
        Ok(true)
    );
    assert_eq!(user.get_message_time(), 0);
    let timer = user
        .get_message::<Error>(MessageFilter::default(), |_| unreachable!())
        .unwrap()
        .unwrap();
    assert_eq!((timer.id, timer.wparam, timer.time), (WM_TIMER, 9, 3));
    assert_eq!(user.get_message_time(), 3);

    user.post_quit_message(-7);
    user.advance_time(5).unwrap();
    let quit = user
        .get_message::<Error>(MessageFilter::default(), |_| unreachable!())
        .unwrap()
        .unwrap();
    assert_eq!((quit.id, quit.wparam as i32, quit.time), (WM_QUIT, -7, 3));
    assert_eq!(user.get_message_time(), 3);
    assert_eq!(user.get_tick_count(), 5);

    user.invalidate_rect(window, None, true).unwrap();
    assert_eq!(user.wait_message::<Error>(|_| unreachable!()), Ok(true));
    assert_eq!(
        user.peek_message(MessageFilter::default(), false)
            .unwrap()
            .id,
        WM_PAINT
    );
    assert_eq!(user.wait_message::<Error>(|_| Ok(false)), Ok(false));
    user.invalidate_rect(window, None, true).unwrap();
    assert_eq!(user.wait_message::<Error>(|_| unreachable!()), Ok(true));
}

#[test]
fn current_time_reads_the_boot_clock_on_demand_and_wraps_message_timestamps() {
    let mut user = User::new(100, 100);
    let mut samples = [0xffff_fffe_u64, 0x1_0000_0003].into_iter();
    let mut boot_clock = || samples.next().ok_or(Error::Capacity);
    let first = get_current_time(&mut boot_clock).unwrap();
    assert_eq!(first, 0xffff_fffe);
    user.advance_time(first).unwrap();
    user.post_message(Message::application(WM_USER, 42, 0))
        .unwrap();

    let current = get_current_time(&mut boot_clock).unwrap();
    assert_eq!(current, 3);
    assert_eq!(get_current_time(boot_clock), Err(Error::Capacity));
    assert_eq!(user.get_tick_count(), first);
    user.advance_time(current).unwrap();
    let posted = user.peek_message(MessageFilter::default(), true).unwrap();
    assert_eq!(current.wrapping_sub(posted.time), 5);
    assert_eq!(user.get_message_time(), first);
    assert_eq!(user.advance_time(2), Err(Error::InvalidParameter));
    assert_eq!(user.get_tick_count(), 3);
}

#[test]
fn invalidated_region_clips_drawing_and_closing_a_window_exposes_its_sibling() {
    let mut user = User::new(12, 8);
    let class = class(&mut user);
    let back = window(&mut user, class, None, Rect::new(1, 1, 9, 7));
    let front = window(&mut user, class, None, Rect::new(5, 2, 11, 6));
    let child = window(&mut user, class, Some(back), Rect::new(1, 2, 5, 4));
    assert_eq!(user.window_from_point(Point::new(5, 3)), Some(front));
    assert_eq!(user.window_from_point(Point::new(3, 3)), Some(child));
    assert_eq!(
        user.client_to_screen(child, Point::new(2, 1)),
        Ok(Point::new(4, 4))
    );
    assert!(!user
        .visible_region(child)
        .unwrap()
        .contains(Point::new(5, 4)));

    let mut pixels = [0; 12 * 8];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(12, 8, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let first = Rect::new(0, 0, 1, 2);
    let second = Rect::new(2, 0, 3, 2);
    user.validate_rect(back, None).unwrap();
    user.invalidate_rect(back, Some(first), true).unwrap();
    user.invalidate_rect(back, Some(second), false).unwrap();
    user.validate_rect(back, Some(Rect::new(0, 0, 1, 1)))
        .unwrap();

    let filter = MessageFilter {
        window: Some(back),
        range: Some((WM_PAINT, WM_PAINT)),
    };
    assert_eq!(user.peek_message(filter, true).unwrap().window, Some(back));
    let now_dirty = user.get_update_rect(back).unwrap();
    assert!(user
        .paint(back, &mut gdi, dc, |_, _, _| Err(
            dcpu32_gdi::Error::Capacity
        ))
        .is_err());
    assert_eq!(user.get_update_rect(back).unwrap(), now_dirty);
    let bounds = user.get_client_rect(back).unwrap();
    user.paint(back, &mut gdi, dc, |gdi, dc, paint| {
        assert!(paint.erase_background);
        assert_eq!(paint.rect, Rect::new(0, 0, 3, 2));
        gdi.pat_blt(dc, bounds, Rop3::WHITENESS)
    })
    .unwrap();

    assert_eq!(user.get_update_rect(back), Ok(None));
    assert_eq!(gdi.dc_origin(dc), Ok(Point::new(0, 0)));
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 1)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 2)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 1)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(3, 1)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(7, 3)), Ok(ColorRef::BLACK));
    user.destroy_window(front).unwrap();
    assert_eq!(user.peek_message(filter, true).unwrap().window, Some(back));
    user.paint(back, &mut gdi, dc, |gdi, dc, _| {
        gdi.pat_blt(dc, bounds, Rop3::WHITENESS)
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(7, 3)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::BLACK));
}

#[test]
fn oem_consuming_reads_keep_the_first_observed_quit_available() {
    thread_local! {
        static POINTER: std::cell::Cell<Point> = const { std::cell::Cell::new(Point::new(0, 0)) };
    }
    let mut user = User::new(80, 50).with_pointer_session(PointerSession {
        positions: || Ok(PointerPositions { current: POINTER.get(), routed: POINTER.get(), mouse_present: None }),
        update: |point| {
            POINTER.set(point);
            Ok(())
        },
        clip: |_| Ok(()),
    });
    let unrelated = MessageFilter::from_oem_bounds(None, WM_USER + 1, WM_USER + 1);
    user.advance_time(5).unwrap();
    user.set_cursor_pos(Point::new(1, 2)).unwrap();
    user.post_message(Message::application(WM_USER, 7, 0)).unwrap();
    user.advance_time(17).unwrap();
    user.set_cursor_pos(Point::new(3, 4)).unwrap();
    user.post_quit_message(-30);
    assert_eq!(user.peek_message_checked(unrelated, true), Ok(None));
    assert_eq!(user.peek_message_checked(MessageFilter::default(), true).unwrap().unwrap().wparam, 7);
    let quit = user.get_message_checked::<Error>(unrelated, |_| unreachable!()).unwrap().unwrap();
    assert_eq!((quit.id, quit.wparam as i32), (WM_QUIT, -30));
    assert_eq!((user.get_message_time(), user.get_message_pos()), (5, Point::new(1, 2)));
    user.post_quit_message(77);
    user.post_message(Message::application(WM_USER, 8, 0)).unwrap();
    assert_eq!(user.peek_message_checked(MessageFilter::default(), true), Ok(Some(quit)));
    assert_eq!(user.get_message_checked::<Error>(unrelated, |_| unreachable!()), Ok(Some(quit)));
    assert_eq!((user.get_message_time(), user.get_message_pos()), (5, Point::new(1, 2)));
    assert_eq!(user.peek_message(MessageFilter::default(), true), Some(quit));
    assert_eq!((user.get_message_time(), user.get_message_pos()), (17, Point::new(3, 4)));
    assert_eq!(user.peek_message(MessageFilter::default(), true).unwrap().wparam, 8);
}

#[test]
fn first_quit_code_survives_filters_and_an_observed_quit_precedes_later_posts() {
    let mut user = User::new(80, 50);
    let unrelated = MessageFilter { window: None, range: Some((WM_USER + 1, WM_USER + 1)) };
    user.post_message(Message::application(WM_USER, 1, 0)).unwrap();
    user.post_quit_message(-2);
    user.advance_time(17).unwrap();
    user.post_quit_message(42);
    assert_eq!(user.peek_message(unrelated, false), None);
    assert_eq!(user.peek_message(MessageFilter::default(), true).unwrap().wparam, 1);
    let quit = user.peek_message(unrelated, false).unwrap();
    assert_eq!((quit.id, quit.wparam as i32, quit.time), (WM_QUIT, -2, 0));
    user.post_message(Message::application(WM_USER, 2, 0)).unwrap();
    assert_eq!(user.peek_message(MessageFilter::default(), true), Some(quit));
    assert_eq!(user.peek_message(MessageFilter::default(), true).unwrap().wparam, 2);
}

#[test]
fn task_capacity_preserves_queued_posts_and_bounds_translation() {
    let mut user = User::new(80, 50);
    let class = class(&mut user);
    let window = window(&mut user, class, None, Rect::new(2, 2, 40, 35));
    user.set_focus(Some(window)).unwrap();
    user.set_message_queue_capacity(2).unwrap();
    user.post_message(Message::application(WM_USER, 7, 0)).unwrap();
    let key = Message::window(window, WM_KEYDOWN, 65, 0);
    assert_eq!(user.translate_message_with_layout(&key, |_| KeyTranslation::Characters(&['a', 'b'])), Err(Error::Capacity));
    user.post_message(Message::application(WM_USER, 8, 0)).unwrap();
    user.post_key(65, true).unwrap();
    assert_eq!(user.set_message_queue_capacity(1), Err(Error::Capacity));
    assert_eq!(user.set_message_queue_capacity(0), Err(Error::InvalidParameter));
    assert_eq!(user.set_message_queue_capacity(u32::MAX), Err(Error::InvalidParameter));
    assert_eq!(user.available_message_slots(), 0);
    user.post_key(65, true).unwrap();
    user.post_key(66, true).unwrap();
    let filter = MessageFilter::default();
    assert_eq!(user.peek_message(filter, true).unwrap().wparam, 7);
    user.set_message_queue_capacity(1).unwrap();
    assert_eq!(user.available_message_slots(), 0);
    assert_eq!(user.peek_message(filter, true).unwrap().wparam, 8);
    assert_eq!(user.peek_message(filter, true).unwrap().lparam, 2);
    assert_eq!(user.peek_message(filter, true).unwrap().wparam, 66);
    assert_eq!(user.available_message_slots(), 1);
}

#[test]
fn timer_interrupt_wraps_coalesces_and_retains_sparse_slots() {
    let mut user = User::new(100, 100);
    user.advance_time(u32::MAX - 1).unwrap();
    assert_eq!(user.timer_slot_limit(), 0);
    let first = user.set_timer_with_proc(None, 0, 1, None).unwrap();
    let last = user.set_system_timer(None, 0, 2, None).unwrap();
    assert_eq!(user.timer_slot_limit(), 2);
    user.timer_tick().unwrap();
    user.timer_tick().unwrap();
    assert_eq!(*user.tick_counter(), 0);
    assert_eq!(user.get_tick_count(), 0);
    let filter = MessageFilter::default();
    assert_eq!(user.peek_message(filter, true).unwrap().id, WM_SYSTIMER);
    assert_eq!(user.peek_message(filter, true).unwrap().id, WM_TIMER);
    assert!(user.peek_message(filter, true).is_none());
    assert_eq!(user.kill_timer_for(None, first), Ok(true));
    assert_eq!(user.timer_slot_limit(), 2);
    assert_eq!(user.kill_system_timer(None, last), Ok(true));
    assert_eq!(user.timer_slot_limit(), 0);
}

#[test]
fn set_timer2_returns_the_slot_and_kill_timer2_reports_the_new_boundary() {
    let mut user = User::new_with_oem_timing(80, 60);
    let class = class(&mut user);
    let owner = window(&mut user, class, None, Rect::new(0, 0, 50, 50));
    let application = TimerKind::Application;
    let system = TimerKind::System;

    let first = user.set_timer2(application, Some(owner), 700, 0, None).unwrap();
    let second = user.set_timer2(system, Some(owner), 0, 0, None).unwrap();
    assert_eq!((first.index(), first.oem_offset()), (0, 0x4eef));
    assert_eq!((second.index(), second.oem_offset()), (1, 0x4eff));
    assert_eq!(user.set_timer2(application, Some(owner), 700, 0, None), Ok(first));
    user.validate_rect(WindowHandle::DESKTOP, None).unwrap();
    user.validate_rect(owner, None).unwrap();
    user.timer_tick().unwrap();
    let filter = MessageFilter::default();
    let system_timer = user.peek_message(filter, true).unwrap();
    let application_timer = user.peek_message(filter, true).unwrap();
    assert_eq!((system_timer.id, system_timer.wparam), (WM_SYSTIMER, 0));
    assert_eq!((application_timer.id, application_timer.wparam), (WM_TIMER, 700));
    assert_eq!(user.kill_timer2(application, Some(owner), 700), Ok(Some(2)));
    assert_eq!(user.kill_timer2(application, Some(owner), 700), Ok(None));
    assert_eq!(user.kill_timer2(system, Some(owner), 0), Ok(Some(0)));
}

#[test]
fn oem_set_timer_returns_offsets_and_delivers_windowless_offsets() {
    let mut user = User::new_with_oem_timing(80, 60);
    let class = class(&mut user);
    let owner = window(&mut user, class, None, Rect::new(0, 0, 40, 40));
    let application = TimerKind::Application;
    let system = TimerKind::System;
    let ordinary_messages = MessageFilter::from_oem_bounds(None, WM_TIMER, WM_TIMER);
    let system_messages = MessageFilter::from_oem_bounds(Some(owner), WM_SYSTIMER, WM_SYSTIMER);

    let offset = user.set_timer_oem(application, None, 0, 0, None).unwrap();
    assert_eq!(offset, 0x4eef);
    assert_eq!(user.set_timer_oem(application, None, 1, 0, None), Ok(0x4eff));
    assert_eq!(user.set_timer_oem(system, Some(owner), 0x1_0280, 0, None), Ok(0x4f0f));
    user.timer_tick().unwrap();
    assert_eq!(user.peek_message(system_messages, true).unwrap().wparam, 0x1_0280);
    assert_eq!(user.peek_message(ordinary_messages, true).unwrap().wparam, 0x4eff);
    assert_eq!(user.peek_message(ordinary_messages, false).unwrap().wparam, offset);

    let callback: WindowProc = |_, message| message.wparam as i32;
    assert_eq!(user.set_timer_oem(application, None, offset, 0, Some(callback)), Ok(offset));
    assert!(user.peek_message(ordinary_messages, false).is_none());
    user.timer_tick().unwrap();
    assert_eq!(user.peek_message(ordinary_messages, true).unwrap().wparam, 0x4eff);
    let message = user.peek_message(ordinary_messages, true).unwrap();
    assert_eq!(user.dispatch_message(message), Ok(offset as i32));
    assert_eq!(user.kill_timer_oem(application, None, offset), Ok(0x4f1f));

    let native = user.set_timer_with_proc(None, 0, 0, None).unwrap();
    assert_eq!(native, 1);
    user.timer_tick().unwrap();
    assert_eq!(user.peek_message(ordinary_messages, true).unwrap().wparam, 0x4eff);
    assert_eq!(user.peek_message(ordinary_messages, true).unwrap().wparam, native);
}

#[test]
fn oem_kill_timer_entries_return_the_boundary_and_discard_due_timers() {
    let mut user = User::new_with_oem_timing(80, 60);
    let class = class(&mut user);
    let owner = window(&mut user, class, None, Rect::new(0, 0, 40, 40));
    let other = window(&mut user, class, None, Rect::new(40, 0, 80, 40));
    let ordinary = TimerKind::Application;
    let system = TimerKind::System;
    let wide_id = 0x1_0280;
    user.set_timer2(ordinary, Some(owner), wide_id, 0, None).unwrap();
    user.set_timer2(system, Some(owner), wide_id, 0, None).unwrap();
    user.set_timer2(system, Some(owner), 0, 0, None).unwrap();
    user.timer_tick().unwrap();

    assert_eq!(user.kill_timer_oem(ordinary, Some(other), wide_id), Ok(0));
    assert_eq!(user.kill_timer_oem(ordinary, Some(owner), wide_id & 0xffff), Ok(0));
    assert_eq!(user.kill_timer_oem(ordinary, Some(owner), wide_id), Ok(0x4f1f));
    assert_eq!(user.kill_timer_oem(ordinary, Some(owner), wide_id), Ok(0));
    assert_eq!(user.kill_timer_oem(system, Some(owner), 0), Ok(0x4f0f));
    let application_messages = MessageFilter::from_oem_bounds(Some(owner), WM_TIMER, WM_TIMER);
    let system_messages = MessageFilter::from_oem_bounds(Some(owner), WM_SYSTIMER, WM_SYSTIMER);
    assert!(user.peek_message(application_messages, true).is_none());
    assert_eq!(user.peek_message(system_messages, false).unwrap().wparam, wide_id);
    assert_eq!(user.kill_timer_oem(system, Some(owner), wide_id), Ok(0x4eef));
    assert!(user.peek_message(system_messages, true).is_none());
    assert_eq!(user.kill_timer_oem(system, Some(owner), wide_id), Ok(0));

    let slot = user.set_timer2(ordinary, None, 0, 0, None).unwrap();
    assert_eq!(user.kill_timer_oem(ordinary, None, slot.index() + 1), Ok(0));
    assert_eq!(user.kill_timer_oem(ordinary, None, slot.oem_offset() + 1), Ok(0));
    assert_eq!(user.kill_timer_oem(system, None, slot.oem_offset()), Ok(0));
    assert_eq!(user.kill_timer_oem(ordinary, None, slot.oem_offset()), Ok(0x4eef));
}

#[test]
fn kill_timer2_stops_the_local_timer_if_the_result_is_lost_after_commit() {
    let identity = SessionWindow { process: 7, id: 11 };
    let mut user = User::new_with_oem_timing(80, 60).with_window_session(WindowSession {
        process: || Ok(7),
        acquire: |previous| Ok(previous.unwrap_or(SessionWindow { process: 7, id: 11 })),
        update_focus: |_, _| Ok(None),
        capture_owner: || Ok(None),
        update_capture: |_, _| Ok(None),
        update_system_modal: |_, _| Ok(None),
        caret_position: || Ok(Point::default()),
        update_caret: |_, _| Ok(true),
        publish_popup_owner: |_, _| Ok(()),
        publish_window_relation: |_, _, _| Ok(()),
        read_parent_client: |_, _| Err(Error::Unsupported),
        notify_popup_owner_visibility: |_, _| Ok(()),
        publish_structural_parent: |_, _| Ok(()),
        raise_child: |_| Ok(()),
        publish_client_bounds: |_| Ok(()),
        publish_child_pointer_bounds: |_| Ok(()),
        update_property_atom: |_, _, _| Ok(()),
        publish_classes: |_| Ok(0),
        publish_top_level: |_| Ok(()),
        send_size_box_command: |_, _, _, _, _| Err(Error::Unsupported),
        send_broadcast: |_, _, _, _| Err(Error::Unsupported),
        prepare_release: |_, _, _| Ok(()),
        release: |_, _| Ok(()),
    }).with_timer_session(TimerSession {
        process: || Ok(7),
        occupied: || Ok(0),
        update: |_, _| Ok(true),
        cancel: |timer, commit| {
            assert_eq!(timer.owner, SessionWindow { process: 7, id: 0 });
            commit();
            Err(Error::WindowSession(5))
        },
    });
    assert_eq!(user.session_window(WindowHandle::DESKTOP), Ok(identity));
    let kind = TimerKind::System;
    let id = user.set_system_timer(None, 0, 0, None).unwrap();
    assert_eq!(user.kill_timer2(kind, None, id), Err(Error::WindowSession(5)));
    assert_eq!(user.next_timer_timeout(), None);
    assert_eq!(user.kill_timer2(kind, None, id), Ok(None));
}

#[test]
fn local_post_captures_the_shared_pointer_when_it_enters_the_queue() {
    thread_local! {
        static POINTER: std::cell::Cell<Point> = const { std::cell::Cell::new(Point::new(7, 9)) };
    }
    let mut user = User::new(80, 60).with_pointer_session(PointerSession {
        positions: || Ok(PointerPositions { current: POINTER.get(), routed: POINTER.get(), mouse_present: None }),
        update: |point| {
            POINTER.set(point);
            Ok(())
        },
        clip: |_| Ok(()),
    });
    assert_eq!(user.get_cursor_pos(), Point::new(7, 9));
    user.post_message(Message::application(WM_USER, 0, 0)).unwrap();
    user.set_cursor_pos(Point::new(22, 33)).unwrap();
    assert_eq!(POINTER.get(), Point::new(22, 33));
    let filter = MessageFilter::from_oem_bounds(None, WM_USER, WM_USER);
    let message = user.peek_message(filter, true).unwrap();
    assert_eq!(message.screen_point, Point::new(7, 9));
    assert_eq!(user.get_message_pos(), Point::new(7, 9));
    assert_eq!(user.get_cursor_pos(), Point::new(22, 33));
}

#[test]
fn desktop_hooks_observe_queue_reads_sends_and_dispatches_in_order() {
    let mut user = User::new(80, 60);
    let class = class(&mut user);
    let target = window(&mut user, class, None, Rect::new(0, 0, 50, 50));
    user.set_windows_hook(WH_CALLWNDPROC, Some(|_, msg, _| {
        msg.wparam += 7;
        true
    })).unwrap();
    user.set_windows_hook(WH_GETMESSAGE, Some(|_, msg, _| {
        msg.wparam += 3;
        true
    })).unwrap();
    assert!(user.window_hook_slots()[4].is_some());
    user.send_message(target, WM_USER, 2, 0).unwrap();
    assert_eq!(user.window_data(target), Ok(9));
    user.post_message(Message::window(target, WM_USER, 10, 0)).unwrap();
    let filter = MessageFilter { window: Some(target), range: Some((WM_USER, WM_USER)) };
    assert_eq!(user.peek_message(filter, false).unwrap().wparam, 13);
    let message = user.peek_message(filter, true).unwrap();
    assert_eq!(message.wparam, 13);
    user.dispatch_message(message).unwrap();
    assert_eq!(user.window_data(target), Ok(20));
    assert!(user.set_windows_hook(WH_CALLWNDPROC, None).unwrap().is_some());
    user.send_message(target, WM_USER, 1, 0).unwrap();
    assert_eq!(user.window_data(target), Ok(1));
}

#[test]
fn application_posts_survive_input_purge_and_quit_keeps_its_queue_record() {
    let mut user = User::new(80, 60);
    user.receive_posted_message_with_pointer(None, WM_CHAR, 0xa123_4567, -9, 55_000, Point::new(3, 5)).unwrap();
    user.receive_posted_message_with_pointer(None, WM_QUIT, 42, -7, 110_000, Point::new(7, 9)).unwrap();
    user.receive_session_system_modal(Some(SessionWindow { process: 90, id: 20 }));
    user.post_quit_message(88);
    let application = MessageFilter::application_messages(None);
    let character = user.peek_message_checked(application, true).unwrap().unwrap();
    assert_eq!((character.id, character.window, character.wparam, character.lparam), (WM_CHAR, None, 0xa123_4567, -9));
    let posted = user.peek_message_checked(application, true).unwrap().unwrap();
    assert_eq!((posted.id, posted.window, posted.wparam, posted.lparam), (WM_QUIT, None, 42, -7));
    assert_eq!((user.get_message_time(), user.get_message_pos()), (110, Point::new(7, 9)));
    let quit = user.peek_message_checked(application, true).unwrap().unwrap();
    assert_eq!((quit.id, quit.window, quit.wparam, quit.lparam), (WM_QUIT, None, 88, 0));
    assert_eq!((user.get_message_time(), user.get_message_pos()), (110, Point::new(7, 9)));
}
