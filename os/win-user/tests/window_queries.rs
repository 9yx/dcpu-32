use dcpu32_win_user::{Class, ClassHandle, Point, Rect, User, WindowHandle, WindowSpec};

fn add_window(
    user: &mut User,
    class: ClassHandle,
    parent: Option<WindowHandle>,
    rect: Rect,
    title: &[u8],
) -> WindowHandle {
    user.create_window(WindowSpec {
        class,
        parent,
        rect,
        title,
        visible: true,
    })
    .unwrap()
}

#[test]
fn top_level_queries_group_popups_and_keep_an_enumeration_snapshot() {
    let mut user = User::new(100, 100);
    let class = user
        .register_class(
            b"Panel",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let rect = Rect::new(0, 0, 50, 40);
    let back = add_window(&mut user, class, None, rect, b"\xc9toile");
    let front = add_window(&mut user, class, None, rect, b"Front");
    let child = add_window(&mut user, class, Some(front), rect, b"Child");
    let popup = |title: &'static [u8], visible| WindowSpec {
        class,
        parent: None,
        rect,
        title,
        visible,
    };
    let hidden = user
        .create_popup_window(popup(b"Hidden popup", false), Some(front))
        .unwrap();
    assert!(!user.any_popup());
    let shown = user
        .create_popup_window(popup(b"Visible popup", true), Some(back))
        .unwrap();
    assert!(user.any_popup());
    assert_eq!(user.get_window_owner(shown), Ok(Some(back)));
    assert_eq!(user.get_parent(shown), Ok(None));
    assert!(!user.is_child(back, shown));
    assert_eq!(
        user.find_window(Some(b"panel"), Some(b"\xe9TOILE")),
        Some(back)
    );
    assert_eq!(user.find_window(None, Some(b"Hidden popup")), Some(hidden));
    assert_eq!(user.find_window(None, Some(b"Child")), None);
    assert_eq!(user.find_window(Some(b"missing"), None), None);

    let parameter = i32::MIN + 0x10203;
    let mut visited = Vec::new();
    assert!(user.enum_windows(parameter, |_, handle, passed| {
        assert_eq!(passed, parameter);
        visited.push(handle);
        true
    }));
    assert_eq!(visited, [front, back, shown, hidden]);

    visited.clear();
    let mut replacement = None;
    assert!(user.enum_windows(parameter, |user, handle, _| {
        visited.push(handle);
        if handle == front {
            user.destroy_window(back).unwrap();
            replacement = Some(add_window(user, class, None, rect, b"Added later"));
        }
        true
    }));
    assert_eq!(visited, [front, hidden]);
    assert!(user.is_window(child));
    assert!(!user.is_window(shown));
    assert!(!user.any_popup());
    assert_eq!(user.find_window(None, Some(b"Added later")), replacement);
    user.show_window(hidden, true).unwrap();
    assert!(user.any_popup());
}

#[test]
fn child_enumeration_visits_depth_first_and_skips_removed_descendants() {
    let mut user = User::new(40, 40);
    let class = user
        .register_class(
            b"Tree",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let rect = Rect::new(0, 0, 20, 20);
    let parent = add_window(&mut user, class, None, rect, b"Parent");
    let back = add_window(&mut user, class, Some(parent), rect, b"Back");
    let front = add_window(&mut user, class, Some(parent), rect, b"Front");
    let grandchild = add_window(&mut user, class, Some(front), rect, b"Grandchild");
    let owned = user
        .create_popup_window(
            WindowSpec {
                class,
                parent: None,
                rect,
                title: b"Owned",
                visible: true,
            },
            Some(parent),
        )
        .unwrap();
    let mut visited = Vec::new();
    assert_eq!(
        user.enum_child_windows(parent, 7, |_, handle, arg| {
            assert_eq!(arg, 7);
            visited.push(handle);
            handle != grandchild
        }),
        Ok(false)
    );
    assert_eq!(visited, [front, grandchild]);
    visited.clear();
    assert_eq!(
        user.enum_child_windows(parent, 0, |user, handle, _| {
            visited.push(handle);
            if handle == front {
                user.destroy_window(front).unwrap();
            }
            true
        }),
        Ok(true)
    );
    assert_eq!(visited, [front, back]);
    assert!(user.is_window(owned));
}

#[test]
fn child_hit_test_uses_parent_client_coordinates_and_returns_direct_child() {
    let mut user = User::new(100, 100);
    let class = user
        .register_class(
            b"Tree",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let parent = add_window(&mut user, class, None, Rect::new(20, 10, 65, 73), b"Parent");
    let menu = user.create_menu().unwrap();
    user.set_menu(parent, Some(menu)).unwrap();
    let rect = Rect::new(2, 3, 22, 23);
    let back = add_window(&mut user, class, Some(parent), rect, b"Back");
    let front = add_window(&mut user, class, Some(parent), rect, b"Front");
    let grandchild = add_window(
        &mut user,
        class,
        Some(front),
        Rect::new(0, 0, 5, 5),
        b"Grandchild",
    );
    let inside = Point::new(3, 4);
    let screen = user.client_to_screen(parent, inside).unwrap();
    assert_eq!(user.window_from_point(screen), Some(grandchild));
    assert_eq!(
        user.child_window_from_point(parent, inside),
        Ok(Some(front))
    );
    user.enable_window(front, false).unwrap();
    assert_eq!(user.child_window_from_point(parent, inside), Ok(Some(back)));
    user.show_window(back, false).unwrap();
    assert_eq!(
        user.child_window_from_point(parent, inside),
        Ok(Some(parent))
    );
    assert_eq!(
        user.child_window_from_point(parent, Point::new(-1, 0)),
        Ok(None)
    );
}
