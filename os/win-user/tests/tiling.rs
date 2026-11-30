use dcpu32_win_user::*;

fn create_hidden(user: &mut User, class: ClassHandle) -> WindowHandle {
    user.create_window(WindowSpec {
        class,
        parent: None,
        rect: Rect::new(0, 0, 1, 1),
        title: b"",
        visible: false,
    })
    .unwrap()
}

fn open(user: &mut User, class: ClassHandle, column: TileColumn) -> WindowHandle {
    let window = create_hidden(user, class);
    assert_eq!(
        user.show_window_mode(window, ShowWindowMode::Column(column)),
        Ok(false)
    );
    window
}

fn tile_input(user: &mut User, id: u32) {
    let event = user
        .peek_message(
            MessageFilter {
                window: None,
                range: Some((id, id)),
            },
            true,
        )
        .unwrap();
    user.dispatch_message(event).unwrap();
}

fn tile_key(user: &mut User, key: u32) {
    user.post_key(key, true).unwrap();
    tile_input(user, WM_KEYDOWN);
}

fn tile_mouse(user: &mut User, id: u32, point: Point) {
    user.post_mouse(id, point, 0).unwrap();
    tile_input(user, id);
}

#[test]
fn dragging_a_caption_to_the_center_swaps_tiles_on_release() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let style = user.get_window_long(left, GWL_STYLE).unwrap();
    user.set_window_long(left, GWL_STYLE, style | WS_CAPTION)
        .unwrap();
    let left_rect = user.get_window_rect(left).unwrap();
    let right_rect = user.get_window_rect(right).unwrap();
    let caption = Point::new(10, 5);
    let center = Point::new(500, 100);
    user.post_mouse(WM_LBUTTONDOWN, caption, 0).unwrap();
    tile_input(&mut user, WM_NCLBUTTONDOWN);
    tile_mouse(&mut user, WM_MOUSEMOVE, center);
    assert_eq!(user.window_move_outline(), Some(right_rect));
    assert_eq!(user.get_window_rect(left), Ok(left_rect));
    assert_eq!(user.get_window_rect(right), Ok(right_rect));
    tile_key(&mut user, 0x1b);
    assert_eq!(user.get_window_rect(left), Ok(left_rect));
    assert_eq!(user.get_capture(), None);

    user.send_message(left, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, center);
    assert_eq!(user.get_window_rect(left), Ok(right_rect));
    assert_eq!(user.get_window_rect(right), Ok(left_rect));
    assert_eq!(user.window_move_outline(), None);
}

#[test]
fn dropping_next_to_rows_and_columns_inserts_a_tile_at_the_selected_edge() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let tile = open(&mut user, class, TileColumn::Rightmost);
    let upper = open(&mut user, class, TileColumn::NewRightmost);
    let lower = open(&mut user, class, TileColumn::Rightmost);
    user.send_message(tile, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(480, 132));
    assert_eq!(user.get_window_rect(upper), Ok(Rect::new(0, 0, 640, 68)));
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 68, 640, 136)));
    assert_eq!(user.get_window_rect(lower), Ok(Rect::new(0, 136, 640, 272)));

    user.send_message(tile, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(2, 36));
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 0, 320, 272)));
    assert_eq!(user.get_window_rect(upper), Ok(Rect::new(320, 0, 640, 136)));
    assert_eq!(
        user.get_window_rect(lower),
        Ok(Rect::new(320, 136, 640, 272))
    );

    user.send_message(upper, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(638, 36));
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 0, 213, 272)));
    assert_eq!(user.get_window_rect(lower), Ok(Rect::new(213, 0, 426, 272)));
    assert_eq!(user.get_window_rect(upper), Ok(Rect::new(426, 0, 640, 272)));
}

#[test]
fn icon_drag_rejects_occupied_slots_and_replaces_the_destination_tile() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let icon = open(&mut user, class, TileColumn::Rightmost);
    let tile = open(&mut user, class, TileColumn::NewRightmost);
    assert_eq!(user.close_window(icon), Ok(true));
    let blocker = create_hidden(&mut user, class);
    user.show_window_mode(blocker, ShowWindowMode::IconSlot(1))
        .unwrap();
    assert_eq!(user.set_capture(icon), Err(Error::InvalidWindow));

    tile_mouse(&mut user, WM_LBUTTONDOWN, Point::new(40, 290));
    assert_eq!(user.get_capture(), Some(icon));
    tile_mouse(&mut user, WM_MOUSEMOVE, Point::new(120, 290));
    assert_eq!(user.window_move_outline(), None);
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(120, 290));
    assert_eq!(user.get_window_rect(icon), Ok(Rect::new(0, 272, 80, 300)));

    user.send_message(icon, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    for _ in 0..15 {
        tile_key(&mut user, 0x27);
    }
    assert_eq!(
        user.window_move_outline(),
        Some(Rect::new(160, 272, 240, 300))
    );
    tile_key(&mut user, 0x0d);
    let slot = user.get_window_rect(icon).unwrap();
    assert_eq!(slot, Rect::new(160, 272, 240, 300));

    user.send_message(icon, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(320, 136));
    assert!(!user.is_iconic(icon));
    assert!(user.is_iconic(tile));
    assert_eq!(user.get_window_rect(icon), Ok(Rect::new(0, 0, 640, 272)));
    assert_eq!(user.get_window_rect(tile), Ok(slot));

    user.send_message(icon, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(280, 290));
    assert!(user.is_iconic(icon));
    assert_eq!(
        user.get_window_rect(icon),
        Ok(Rect::new(240, 272, 320, 300))
    );
    user.send_message(tile, WM_SYSCOMMAND, SC_MOVE, 0).unwrap();
    tile_mouse(&mut user, WM_LBUTTONUP, Point::new(50, 80));
    assert!(!user.is_iconic(tile));
    assert_eq!(user.get_window_rect(tile), Ok(Rect::new(0, 0, 640, 272)));
}

#[test]
fn tiled_size_redistributes_columns_when_the_nearest_one_is_too_narrow() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let first = open(&mut user, class, TileColumn::Rightmost);
    let second = open(&mut user, class, TileColumn::NewRightmost);
    let third = open(&mut user, class, TileColumn::NewRightmost);
    let fourth = open(&mut user, class, TileColumn::NewRightmost);
    let lower_second = open(&mut user, class, TileColumn::Numbered(1));
    let before = [first, second, lower_second, third, fourth]
        .map(|window| user.get_window_rect(window).unwrap());
    assert_eq!(before.map(|rect| rect.left), [0, 320, 320, 480, 560]);
    user.send_message(second, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    tile_key(&mut user, 0x26); // The desktop's top edge cannot be selected.
    tile_key(&mut user, 0x27);
    tile_key(&mut user, 0x27);
    let outline = Rect::new(320, 0, 488, 136);
    assert_eq!(
        user.window_move_preview(),
        Some((outline, Some(Rect::new(487, 0, 488, 272))))
    );
    assert_eq!(user.get_window_rect(second), Ok(before[1]));
    assert_eq!(user.get_window_rect(third), Ok(before[3]));
    tile_key(&mut user, 0x0d);
    let after = [first, second, lower_second, third, fourth]
        .map(|window| user.get_window_rect(window).unwrap());
    assert_eq!(
        after,
        [
            before[0],
            outline,
            Rect::new(320, 136, 488, 272),
            Rect::new(488, 0, 564, 272),
            Rect::new(564, 0, 640, 272),
        ]
    );
    assert_eq!(user.get_capture(), None);
}

#[test]
fn tiled_size_redistributes_local_rows_and_leaves_other_columns_intact() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let larger = open(&mut user, class, TileColumn::Rightmost);
    let peer = open(&mut user, class, TileColumn::NewRightmost);
    let active = open(&mut user, class, TileColumn::Numbered(0));
    let third = open(&mut user, class, TileColumn::Numbered(0));
    let fourth = open(&mut user, class, TileColumn::Numbered(0));
    user.send_message(third, WM_SYSCOMMAND, SC_SIZE, 0).unwrap();
    for key in [0x28, 0x26, 0x0d] {
        tile_key(&mut user, key);
    }
    assert_eq!(user.get_window_rect(third), Ok(Rect::new(0, 204, 320, 230)));
    assert_eq!(
        user.get_window_rect(fourth),
        Ok(Rect::new(0, 230, 320, 272))
    );
    user.send_message(active, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    for key in [0x28, 0x28, 0x28, 0x28] {
        tile_key(&mut user, key);
    }
    assert_eq!(
        user.window_move_outline(),
        Some(Rect::new(0, 136, 320, 228))
    );
    assert_eq!(
        user.get_window_rect(active),
        Ok(Rect::new(0, 136, 320, 204))
    );
    tile_key(&mut user, 0x1b);
    assert_eq!(
        user.get_window_rect(active),
        Ok(Rect::new(0, 136, 320, 204))
    );

    user.send_message(active, WM_SYSCOMMAND, SC_SIZE, 0)
        .unwrap();
    for key in [0x28, 0x28, 0x28, 0x28, 0x0d] {
        tile_key(&mut user, key);
    }
    assert_eq!(user.get_window_rect(larger), Ok(Rect::new(0, 0, 320, 136)));
    assert_eq!(
        user.get_window_rect(active),
        Ok(Rect::new(0, 136, 320, 228))
    );
    assert_eq!(user.get_window_rect(third), Ok(Rect::new(0, 228, 320, 249)));
    assert_eq!(
        user.get_window_rect(fourth),
        Ok(Rect::new(0, 249, 320, 272))
    );
    assert_eq!(user.get_window_rect(peer), Ok(Rect::new(320, 0, 640, 272)));
}

#[test]
fn tiled_grow_box_selects_shared_edges_and_commits_both_axes() {
    let mut user = User::new(640, 300);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let upper = open(&mut user, class, TileColumn::NewRightmost);
    let lower = open(&mut user, class, TileColumn::Rightmost);
    let style = user.get_window_long(lower, GWL_STYLE).unwrap();
    user.set_window_long(lower, GWL_STYLE, style | WS_CAPTION | WS_SIZEBOX)
        .unwrap();
    user.post_mouse(WM_LBUTTONDOWN, Point::new(635, 140), 0)
        .unwrap();
    tile_input(&mut user, WM_NCLBUTTONDOWN);
    assert_eq!(user.get_capture(), Some(lower));

    let pointer = Point::new(312, 128);
    user.post_mouse(WM_MOUSEMOVE, pointer, 0).unwrap();
    tile_input(&mut user, WM_MOUSEMOVE);
    let resized = Rect::new(312, 128, 640, 272);
    assert_eq!(
        user.window_move_preview(),
        Some((resized, Some(Rect::new(312, 0, 313, 272))))
    );
    assert_eq!(
        user.get_window_rect(lower),
        Ok(Rect::new(320, 136, 640, 272))
    );
    user.post_mouse(WM_LBUTTONUP, pointer, 0).unwrap();
    tile_input(&mut user, WM_LBUTTONUP);
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 312, 272)));
    assert_eq!(user.get_window_rect(upper), Ok(Rect::new(312, 0, 640, 128)));
    assert_eq!(user.get_window_rect(lower), Ok(resized));
    assert_eq!(user.window_move_preview(), None);
}

#[test]
fn column_modes_split_local_rows_and_columns_and_retile_on_removal() {
    let mut user = User::new(101, 101);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: |user, msg| {
                    if msg.id == WM_SIZE && msg.wparam == SIZENORMAL {
                        let window = msg.window.unwrap();
                        let client = user.get_client_rect(window).unwrap();
                        assert_eq!(msg.client_point, Point::new(client.right, client.bottom));
                        user.set_window_data(window, client.bottom as u32).unwrap();
                    }
                    user.def_window_proc(msg)
                },
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 101, 73)));
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let lower_right = open(&mut user, class, TileColumn::Rightmost);
    let lower_left = open(&mut user, class, TileColumn::Numbered(0));
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 50, 36)));
    assert_eq!(
        user.get_window_rect(lower_left),
        Ok(Rect::new(0, 36, 50, 73))
    );
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(50, 0, 101, 36)));
    assert_eq!(
        user.get_window_rect(lower_right),
        Ok(Rect::new(50, 36, 101, 73))
    );
    assert_eq!(user.window_data(lower_right), Ok(37));
    let far_right = open(&mut user, class, TileColumn::Numbered(10));
    assert_eq!(
        user.get_window_rect(far_right),
        Ok(Rect::new(75, 0, 101, 73))
    );
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(50, 0, 75, 36)));
    assert_eq!(user.window_from_point(Point::new(95, 70)), Some(far_right));
    assert_eq!(
        user.show_window_mode(right, ShowWindowMode::Column(TileColumn::NewRightmost)),
        Ok(true)
    );
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(50, 0, 75, 36)));

    user.close_window(lower_right).unwrap();
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(50, 0, 75, 73)));
    assert_eq!(user.window_data(right), Ok(73));
    user.destroy_window(far_right).unwrap();
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(50, 0, 101, 73)));
    user.open_icon(lower_right).unwrap();
    assert_eq!(
        user.get_window_rect(lower_right),
        Ok(Rect::new(0, 54, 50, 73))
    );

    let replacement = create_hidden(&mut user, class);
    assert_eq!(
        user.show_window_mode(replacement, ShowWindowMode::Swap(left)),
        Ok(false)
    );
    assert_eq!(
        user.get_window_rect(replacement),
        Ok(Rect::new(0, 0, 50, 36))
    );
    assert_eq!(
        user.move_window(replacement, Rect::new(4, 4, 5, 5)),
        Err(Error::Unsupported)
    );
    user.show_window(replacement, false).unwrap();
    assert_eq!(
        user.get_window_rect(lower_left),
        Ok(Rect::new(0, 0, 50, 54))
    );
    user.show_window(replacement, true).unwrap();
    assert_eq!(
        user.get_window_rect(replacement),
        Ok(Rect::new(50, 36, 101, 73))
    );
}

#[test]
fn restoring_a_tile_uses_the_icons_x_coordinate_in_the_current_layout() {
    let mut user = User::new(160, 108);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Rightmost);
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let window = open(&mut user, class, TileColumn::Rightmost);
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(80, 40, 160, 80)));

    assert_eq!(user.close_window(window), Ok(true));
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 80, 80, 108)));
    assert_eq!(user.open_icon(window), Ok(true));
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 40, 80, 80)));
    assert_eq!(user.get_window_rect(right), Ok(Rect::new(80, 0, 160, 80)));

    user.show_window_mode(window, ShowWindowMode::IconSlot(1))
        .unwrap();
    assert_eq!(
        user.get_window_rect(window),
        Ok(Rect::new(80, 80, 160, 108))
    );
    user.send_message(window, WM_SYSCOMMAND, SC_ICON, 0)
        .unwrap();
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(80, 40, 160, 80)));

    user.show_window_mode(window, ShowWindowMode::IconSlot(1))
        .unwrap();
    user.destroy_window(left).unwrap();
    assert_eq!(user.open_icon(window), Ok(true));
    assert_eq!(user.get_window_rect(window), Ok(Rect::new(0, 40, 160, 80)));
}

#[test]
fn a_one_pixel_neighbor_rebalances_the_available_axis() {
    for column in [TileColumn::Rightmost, TileColumn::NewRightmost] {
        let mut user = User::new(5, 33);
        let class = user
            .register_class(
                b"Tile",
                Class {
                    procedure: User::def_window_proc,
                },
            )
            .unwrap();
        let windows: [_; 5] = core::array::from_fn(|_| open(&mut user, class, column));
        for (index, window) in windows.into_iter().enumerate() {
            let start = index as i32;
            let expected = if column == TileColumn::Rightmost {
                Rect::new(0, start, 5, start + 1)
            } else {
                Rect::new(start, 0, start + 1, 5)
            };
            assert_eq!(user.get_window_rect(window), Ok(expected));
        }
    }
}

#[test]
fn column_capacity_is_atomic_and_zoom_retains_the_current_slot() {
    let mut user = User::new(2, 3);
    let class = user
        .register_class(
            b"Tile",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let left = open(&mut user, class, TileColumn::Numbered(0));
    let right = open(&mut user, class, TileColumn::NewRightmost);
    let hidden = create_hidden(&mut user, class);
    for column in [TileColumn::NewRightmost, TileColumn::Numbered(0)] {
        assert_eq!(
            user.show_window_mode(hidden, ShowWindowMode::Column(column)),
            Err(Error::Capacity)
        );
        assert!(!user.is_window_visible(hidden));
        assert_eq!(user.get_window_rect(right), Ok(Rect::new(1, 0, 2, 1)));
    }
    user.show_window_mode(left, ShowWindowMode::Fullscreen)
        .unwrap();
    user.destroy_window(right).unwrap();
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 2, 3)));
    user.send_message(left, WM_SYSCOMMAND, SC_ZOOM, 0).unwrap();
    assert_eq!(user.get_window_rect(left), Ok(Rect::new(0, 0, 2, 1)));
}
