use core::cell::Cell;
use dcpu32_gdi::{font::RasterFont, ColorRef, Gdi};
use dcpu32_win_user::*;

const CONTROL_ID: u32 = 0xabcd_1234;

fn notice(user: &mut User, message: Message) -> i32 {
    if message.id == WM_COMMAND {
        let source = message.source_window.unwrap();
        let owner = message.window.unwrap();
        assert_eq!(message.wparam, CONTROL_ID);
        assert_eq!(user.get_parent(source), Ok(Some(owner)));
        assert_eq!(user.get_class_name(source), Ok(&b"LISTBOX"[..]));
        user.set_window_data(owner, message.lparam as u32).unwrap();
    }
    user.def_window_proc(message)
}

fn listbox(user: &mut User, style: ListBoxStyle) -> (WindowHandle, WindowHandle) {
    let class = user
        .register_class(b"Parent", Class { procedure: notice })
        .unwrap();
    let owner = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 50, 40),
            title: b"",
            visible: true,
        })
        .unwrap();
    let list = user
        .create_listbox(ListBoxSpec {
            parent: owner,
            rect: Rect::new(4, 4, 44, 17),
            visible: true,
            id: CONTROL_ID,
            style,
        })
        .unwrap();
    (owner, list)
}

#[test]
fn sorted_insertion_and_deletion_keep_the_selected_string() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            sorted: true,
            ..ListBoxStyle::default()
        },
    );
    assert_eq!(user.add_listbox_string(list, b"Beta"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"alpha"), Ok(0));
    assert_eq!(user.add_listbox_string(list, b"Gamma"), Ok(2));
    assert_eq!(user.send_message(list, LB_SETCURSEL, 1, 0), Ok(1));
    assert_eq!(user.insert_listbox_string(list, Some(0), b"Zulu"), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(2));
    assert_eq!(user.send_message(list, LB_GETSEL, 2, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETTEXTLEN, 2, 0), Ok(4));
    let mut text = [0xff; 5];
    assert_eq!(user.get_listbox_text(list, 2, &mut text), Ok(4));
    assert_eq!(&text, b"Beta\0");
    assert_eq!(user.send_message(list, LB_DELETESTRING, 0, 0), Ok(3));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(1));
    assert_eq!(
        user.select_listbox_string(list, Some(2), b"AL"),
        Ok(Some(0))
    );
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_RESETCONTENT, 0, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(LB_ERR));
    assert_eq!(user.window_data(owner), Ok(0));
}

#[test]
fn multiple_selection_preserves_high_bits_and_notifies_on_input() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            multiple: true,
            ..ListBoxStyle::default()
        },
    );
    for index in 0..MAX_LIST_ITEMS as u32 {
        assert_eq!(user.add_listbox_string(list, b"A"), Ok(index));
    }
    assert_eq!(user.add_listbox_string(list, b"full"), Err(Error::Capacity));
    assert_eq!(user.window_data(owner), Ok(LBN_ERRSPACE as u32));
    assert_eq!(user.send_message(list, LB_SETSEL, 1, -1), Ok(0));
    assert_eq!(user.send_message(list, LB_SETSEL, 0, 30), Ok(0));
    assert_eq!(user.send_message(list, LB_DELETESTRING, 0, 0), Ok(31));
    assert_eq!(user.send_message(list, LB_GETSEL, 29, 0), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 30, 0), Ok(1));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(LB_ERR));
    let inside = Point::new(5, 5);
    for (id, expected) in [
        (WM_LBUTTONDOWN, LBN_ERRSPACE),
        (WM_LBUTTONUP, LBN_SELCHANGE),
        (WM_LBUTTONDBLCLK, LBN_SELCHANGE),
        (WM_LBUTTONUP, LBN_DBLCLK),
    ] {
        user.post_mouse(id, inside, 0).unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.window, Some(list));
        assert_eq!(message.id, id);
        user.dispatch_message(message).unwrap();
        assert_eq!(user.window_data(owner), Ok(expected as u32));
    }
    assert_eq!(user.get_capture(), None);
}

#[test]
fn keyboard_scrolls_selection_into_view_for_gdi_paint() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            ..ListBoxStyle::default()
        },
    );
    for text in [b"A", b"B", b"C", b"D"] {
        user.add_listbox_string(list, text).unwrap();
    }
    user.set_focus(Some(list)).unwrap();
    user.send_message(list, WM_KEYDOWN, 0x23, 0).unwrap();
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));
    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    user.send_message(list, WM_SETREDRAW, 0, 0).unwrap();
    let filter = MessageFilter {
        window: Some(list),
        ..MessageFilter::default()
    };
    assert!(user.peek_message(filter, true).is_none());
    user.send_message(list, WM_SETREDRAW, 1, 0).unwrap();
    assert_eq!(user.peek_message(filter, true).unwrap().id, WM_PAINT);
    user.paint(list, &mut gdi, dc, |_, _, _| {
        unreachable!("LISTBOX owns its paint")
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 10)), Ok(ColorRef::BLACK));
    let background = ColorRef::rgb(10, 20, 30);
    let ink = ColorRef::rgb(40, 50, 60);
    user.set_sys_colors(&[(COLOR_WINDOW, background), (COLOR_WINDOWTEXT, ink)])
        .unwrap();
    user.paint(list, &mut gdi, dc, |_, _, _| unreachable!())
        .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(background));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 10)), Ok(ink));
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    for id in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        user.post_mouse(id, Point::new(5, 16), 0).unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.window, Some(list));
        user.dispatch_message(message).unwrap();
    }
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
}

#[test]
fn embedded_scrollbar_moves_the_view_and_keeps_selection() {
    let mut user = User::new(80, 100);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            vertical_scroll: true,
            ..ListBoxStyle::default()
        },
    );
    user.move_window(owner, Rect::new(0, 0, 80, 100)).unwrap();
    user.move_window(list, Rect::new(4, 4, 44, 64)).unwrap();
    assert_eq!(user.children(list).count(), 0);
    for _ in 0..18 {
        user.add_listbox_string(list, b"A").unwrap();
    }
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    let mut pixels = [0; 80 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(80, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(list, gdi, dc, |_, _, _| {
            unreachable!("LISTBOX owns its paint")
        })
        .unwrap();
    };
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_scroll_range(list), Ok((0, 8)));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(35, 16)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(35, 17)), Ok(ColorRef::WHITE));

    let mouse = |user: &mut User, id, point| {
        user.post_mouse(id, point, u32::from(id != WM_LBUTTONUP))
            .unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.window, Some(list));
        assert_eq!(message.id, id);
        user.dispatch_message(message).unwrap();
    };
    let down = Point::new(35, 58);
    mouse(&mut user, WM_LBUTTONDOWN, down);
    mouse(&mut user, WM_LBUTTONDOWN, Point::new(5, 5));
    mouse(&mut user, WM_LBUTTONUP, down);
    assert_eq!(user.get_scroll_pos(list), Ok(1));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    paint(&mut user, &mut gdi);
    assert_eq!(user.get_scroll_pos(list), Ok(1));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(35, 19)), Ok(ColorRef::BLACK));

    mouse(&mut user, WM_LBUTTONDOWN, Point::new(35, 22));
    mouse(&mut user, WM_MOUSEMOVE, Point::new(54, 95));
    mouse(&mut user, WM_LBUTTONUP, Point::new(54, 95));
    assert_eq!(user.get_capture(), None);
    assert_eq!(user.get_scroll_pos(list), Ok(8));
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
    assert_eq!(user.window_data(owner), Ok(0));

    let first_row = Point::new(5, 5);
    mouse(&mut user, WM_LBUTTONDOWN, first_row);
    mouse(&mut user, WM_LBUTTONUP, first_row);
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(8));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));
    for index in (10..18).rev() {
        user.delete_listbox_string(list, index).unwrap();
    }
    assert_eq!(user.get_scroll_range(list), Ok((0, 0)));
    paint(&mut user, &mut gdi);
    assert_eq!(gdi.get_pixel(dc, Point::new(35, 22)), Ok(ColorRef::WHITE));
}

#[test]
fn dragging_outside_repeats_and_commits_only_on_release() {
    let mut user = User::new(50, 40);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            vertical_scroll: true,
            ..ListBoxStyle::default()
        },
    );
    for _ in 0..6 {
        user.add_listbox_string(list, b"A").unwrap();
    }
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    let mut pixels = [0; 50 * 40];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(50, 40, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let paint = |user: &mut User, gdi: &mut Gdi<'_>| {
        user.paint(list, gdi, dc, |_, _, _| {
            unreachable!("LISTBOX owns its paint")
        })
        .unwrap();
    };
    paint(&mut user, &mut gdi);

    let timer = MessageFilter {
        window: Some(list),
        range: Some((WM_TIMER, WM_TIMER)),
    };
    let mouse = |user: &mut User, id, point| {
        user.post_mouse(id, point, u32::from(id != WM_LBUTTONUP))
            .unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.id, id);
        assert_eq!(message.window, Some(list));
        user.dispatch_message(message).unwrap();
    };
    mouse(&mut user, WM_LBUTTONDOWN, Point::new(5, 10));
    let below = Point::new(5, 24);
    mouse(&mut user, WM_MOUSEMOVE, below);
    user.advance_time(271).unwrap();
    assert!(user.peek_message(timer, true).is_none());
    for (time, top) in [(272, 1), (544, 2)] {
        user.advance_time(time).unwrap();
        let message = user.peek_message(timer, true).unwrap();
        user.dispatch_message(message).unwrap();
        assert_eq!(user.get_scroll_pos(list), Ok(top));
        assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
        assert_eq!(user.window_data(owner), Ok(0));
        paint(&mut user, &mut gdi);
        assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(5, 10)), Ok(ColorRef::BLACK));
    }
    mouse(&mut user, WM_LBUTTONUP, below);
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(3));
    assert_eq!(user.window_data(owner), Ok(LBN_SELCHANGE as u32));
    assert_eq!(user.get_capture(), None);
    user.advance_time(1100).unwrap();
    assert!(user.peek_message(timer, true).is_none());

    let above = Point::new(5, 1);
    mouse(&mut user, WM_LBUTTONDOWN, Point::new(5, 5));
    mouse(&mut user, WM_MOUSEMOVE, above);
    for (time, top) in [(1452, 1), (1804, 0)] {
        user.advance_time(time).unwrap();
        let message = user.peek_message(timer, true).unwrap();
        user.dispatch_message(message).unwrap();
        assert_eq!(user.get_scroll_pos(list), Ok(top));
    }
    user.advance_time(2200).unwrap();
    assert!(user.peek_message(timer, true).is_none());
    mouse(&mut user, WM_LBUTTONUP, above);
    assert_eq!(user.send_message(list, LB_GETCURSEL, 0, 0), Ok(0));
}

#[test]
fn shift_drag_uses_the_anchor_state_and_capture_loss_discards_the_preview() {
    let mut user = User::new(50, 100);
    let (owner, list) = listbox(
        &mut user,
        ListBoxStyle {
            notify: true,
            multiple: true,
            ..ListBoxStyle::default()
        },
    );
    user.move_window(owner, Rect::new(0, 0, 50, 100)).unwrap();
    user.move_window(list, Rect::new(4, 4, 44, 88)).unwrap();
    for _ in 0..6 {
        user.add_listbox_string(list, b"A").unwrap();
    }
    user.send_message(list, LB_SETSEL, 1, 1).unwrap();
    user.send_message(list, LB_SETSEL, 1, 5).unwrap();
    let mouse = |user: &mut User, id, row| {
        user.post_mouse_with_modifiers(
            id,
            Point::new(5, 5 + row * 14),
            u32::from(id != WM_LBUTTONUP),
            KeyModifiers {
                shift: true,
                control: false,
            },
        )
        .unwrap();
        let message = user.peek_message(MessageFilter::default(), true).unwrap();
        assert_eq!(message.window, Some(list));
        user.dispatch_message(message).unwrap();
    };
    for (id, row) in [(WM_LBUTTONDOWN, 2), (WM_MOUSEMOVE, 4), (WM_LBUTTONUP, 4)] {
        mouse(&mut user, id, row);
    }
    for index in 0..6 {
        assert_eq!(
            user.send_message(list, LB_GETSEL, index, 0),
            Ok(i32::from(index != 0))
        );
    }
    user.set_window_data(owner, 0).unwrap();
    mouse(&mut user, WM_LBUTTONDOWN, 4);
    mouse(&mut user, WM_MOUSEMOVE, 1);
    user.set_capture(owner).unwrap();
    user.release_capture();
    assert_eq!(user.window_data(owner), Ok(0));
    assert_eq!(user.send_message(list, LB_GETSEL, 4, 0), Ok(1));
    for (id, row) in [(WM_LBUTTONDOWN, 4), (WM_MOUSEMOVE, 1), (WM_LBUTTONUP, 1)] {
        mouse(&mut user, id, row);
    }
    for index in 0..6 {
        assert_eq!(
            user.send_message(list, LB_GETSEL, index, 0),
            Ok(i32::from(index == 5))
        );
    }
}

struct DirectoryProbe<'a> {
    entries: &'a [(&'a [u8], u32)],
    enter: &'a Cell<bool>,
    read_error: Option<u32>,
}

impl Directory for DirectoryProbe<'_> {
    fn next_entry(&mut self) -> Result<Option<DirectoryEntry<'_>>, u32> {
        if let Some((&(name, attributes), rest)) = self.entries.split_first() {
            self.entries = rest;
            return Ok(Some(DirectoryEntry { name, attributes }));
        }
        self.read_error.map_or(Ok(None), Err)
    }

    fn enter(&mut self, caption: Option<&mut [u8]>) -> Result<usize, u32> {
        self.enter.set(true);
        if let Some(caption) = caption {
            caption[..5].copy_from_slice(b"/data");
            return Ok(5);
        }
        Ok(0)
    }
}

#[test]
fn directory_list_keeps_navigation_entries_and_returns_safe_path_components() {
    use dcpu32_win_user::resources::{ResourceId, Resources};

    let mut user = User::new(720, 348);
    let resources = Resources::parse(include_bytes!("fixtures/dialog.ne")).unwrap();
    let dialog = user
        .create_dialog(
            &resources,
            ResourceId::Number(9),
            DialogSpec {
                owner: None,
                units: DialogUnits::new(8, 14).unwrap(),
                procedure: None,
            },
        )
        .unwrap()
        .unwrap();
    let list = user.get_dlg_item(dialog, 6).unwrap().unwrap();
    let entered = Cell::new(false);
    let mut pattern = *b"/data/*.TXT\0";
    let entries: &[(&[u8], u32)] = &[
        (b".", DDL_DIRECTORY),
        (b"Manuals", DDL_DIRECTORY),
        (b"alpha.txt", 0),
        (b"Hidden.txt", DDL_HIDDEN),
        (b".secret.txt", DDL_HIDDEN),
        (b"other", 0),
    ];
    user.dlg_dir_list(dialog, &mut pattern, 6, 0xffff, DDL_DIRECTORY, |path| {
        assert_eq!(path, b"/data");
        Ok(DirectoryProbe {
            entries,
            enter: &entered,
            read_error: None,
        })
    })
    .unwrap();
    assert!(entered.get());
    assert_eq!(&pattern[..6], b"*.TXT\0");
    let mut output = [0; 32];
    assert_eq!(user.get_dlg_item_text(dialog, 0xffff, &mut output), Ok(5));
    assert_eq!(&output[..6], b"/data\0");
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(2));
    assert_eq!(user.dlg_dir_select(dialog, 6, &mut output), Ok(None));
    user.send_message(list, LB_SETCURSEL, 0, 0).unwrap();
    assert_eq!(user.dlg_dir_select(dialog, 6, &mut output), Ok(Some(true)));
    assert_eq!(&output[..9], b"Manuals/\0");
    user.send_message(list, LB_SETCURSEL, 1, 0).unwrap();
    assert_eq!(user.dlg_dir_select(dialog, 6, &mut output), Ok(Some(false)));
    assert_eq!(&output[..10], b"alpha.txt\0");

    let file = user
        .insert_listbox_string(list, None, b"[literal]")
        .unwrap();
    user.send_message(list, LB_SETCURSEL, file, 0).unwrap();
    assert_eq!(user.dlg_dir_select(dialog, 6, &mut output), Ok(Some(false)));
    assert_eq!(&output[..10], b"[literal]\0");
}

#[test]
fn lb_dir_appends_eligible_matches_and_preserves_the_list_on_read_error() {
    let mut user = User::new(50, 40);
    let (_, list) = listbox(&mut user, ListBoxStyle::default());
    user.add_listbox_string(list, b"existing").unwrap();
    let entered = Cell::new(false);
    let entries: &[(&[u8], u32)] = &[
        (b"README", DDL_READONLY),
        (b"readme.txt", 0),
        (b".readme", DDL_HIDDEN),
    ];
    let mut directory = DirectoryProbe {
        entries,
        enter: &entered,
        read_error: Some(5),
    };
    assert_eq!(
        user.listbox_directory(list, b"readme.*", DDL_READONLY, &mut directory),
        Err(DirectoryError::Filesystem(5))
    );
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(1));
    directory.entries = entries;
    directory.read_error = None;
    assert_eq!(
        user.listbox_directory(
            list,
            b"readme.*",
            DDL_READONLY | DDL_EXCLUSIVE,
            &mut directory
        ),
        Ok(1)
    );
    assert_eq!(user.send_message(list, LB_GETCOUNT, 0, 0), Ok(2));
    let mut output = [0; 7];
    assert_eq!(user.get_listbox_text(list, 1, &mut output), Ok(6));
    assert_eq!(&output, b"README\0");
    assert!(!entered.get());
}
