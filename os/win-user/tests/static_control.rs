use core::num::NonZeroU32;
use dcpu32_gdi::{font::RasterFont, ColorRef, DcHandle, Gdi, Rop3};
use dcpu32_win_user::*;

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
        title: b"",
        visible: true,
    })
    .unwrap()
}

fn make_dc(gdi: &mut Gdi<'_>, bitmap: dcpu32_gdi::BitmapHandle) -> DcHandle {
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    dc
}

#[test]
fn frame_keeps_the_interior_visible_and_passes_pointer_input_through() {
    let mut user = User::new(60, 60);
    let class = user
        .register_class(
            b"Panel",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let parent = window(&mut user, class, None, Rect::new(0, 0, 60, 60));
    let under = window(&mut user, class, Some(parent), Rect::new(3, 3, 50, 48));
    let frame = user
        .create_static(StaticSpec {
            parent,
            rect: Rect::new(8, 8, 32, 28),
            text: b"",
            visible: true,
            kind: StaticKind::Frame(StaticColor::Black),
        })
        .unwrap();
    let interior = Point::new(10, 10);
    let border = Point::new(8, 8);
    let visible = user.visible_region(under).unwrap();
    assert!(visible.contains(interior));
    assert!(!visible.contains(border));
    assert_eq!(
        user.send_message(frame, WM_NCHITTEST, 0, 0),
        Ok(HTTRANSPARENT)
    );
    assert_eq!(user.set_focus(Some(frame)), Err(Error::InvalidWindow));
    assert_eq!(
        user.create_window(WindowSpec {
            class,
            parent: Some(frame),
            rect: Rect::new(0, 0, 2, 2),
            title: b"",
            visible: true,
        }),
        Err(Error::InvalidWindow)
    );
    assert_eq!(user.window_from_point(border), Some(under));
    user.post_mouse(WM_LBUTTONDOWN, border, 1).unwrap();
    assert_eq!(
        user.peek_message(MessageFilter::default(), true)
            .unwrap()
            .window,
        Some(under)
    );

    let mut pixels = [0; 60 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(60, 60, &mut pixels).unwrap();
    let dc = make_dc(&mut gdi, bitmap);
    user.paint(under, &mut gdi, dc, |gdi, dc, paint| {
        gdi.pat_blt(dc, paint.rect, Rop3::WHITENESS)
    })
    .unwrap();
    user.paint(frame, &mut gdi, dc, |_, _, _| {
        unreachable!("STATIC owns its paint")
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, interior), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, border), Ok(ColorRef::BLACK));
    user.invalidate_rect(under, None, true).unwrap();
    let tint = ColorRef::rgb(35, 73, 105);
    let brush = gdi.create_solid_brush(tint).unwrap();
    gdi.select_brush(dc, brush).unwrap();
    user.paint(under, &mut gdi, dc, |gdi, dc, paint| {
        gdi.pat_blt(dc, paint.rect, Rop3::PATCOPY)
    })
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, interior), Ok(tint));
    let style = user.get_window_long(frame, GWL_STYLE).unwrap();
    assert_eq!(style & 0x1f, 7);
    let fill = (style & !0x1f) | 4;
    assert_eq!(user.set_window_long(frame, GWL_STYLE, fill), Ok(style));
    assert!(!user.visible_region(under).unwrap().contains(interior));
    user.paint(frame, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, interior), Ok(ColorRef::BLACK));
    assert_eq!(user.set_window_word(frame, GWL_STYLE, style), Ok(fill));
    assert!(user.visible_region(under).unwrap().contains(interior));
    assert_eq!(gdi.get_pixel(dc, border), Ok(ColorRef::BLACK));
    let user_item = (style & !0x1f) | 10;
    assert_eq!(user.set_window_long(frame, GWL_STYLE, user_item), Ok(style));
    let ink = ColorRef::rgb(120, 45, 80);
    user.paint(frame, &mut gdi, dc, |gdi, dc, paint| {
        gdi.fill_solid_rect(dc, paint.rect, ink)
    }).unwrap();
    assert_eq!(gdi.get_pixel(dc, interior), Ok(ink));
    assert_eq!(user.set_window_long(frame, GWL_STYLE, (style & !0x1f) | 11), Err(Error::Unsupported));
    assert_eq!(user.get_window_word(frame, GWL_STYLE), Ok(user_item));
}

#[test]
fn static_text_uses_the_source_font_and_gray_fill_tracks_the_system_background() {
    let mut user = User::new(60, 60);
    let class = user
        .register_class(
            b"Panel",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let parent = window(&mut user, class, None, Rect::new(0, 0, 60, 60));
    let static_class = user.find_class(b"Static").unwrap();
    assert_eq!(static_class, ClassHandle::STATIC);
    let label = window(
        &mut user,
        static_class,
        Some(parent),
        Rect::new(2, 2, 30, 16),
    );
    user.set_window_text(label, b"A").unwrap();
    assert_eq!(user.get_class_name(label), Ok(&b"STATIC"[..]));
    assert_eq!(user.send_message(label, WM_GETTEXTLENGTH, 0, 0), Ok(1));
    let gray = user
        .create_static(StaticSpec {
            parent,
            rect: Rect::new(2, 18, 20, 32),
            text: b"",
            visible: true,
            kind: StaticKind::Filled(StaticColor::Gray),
        })
        .unwrap();
    let mut pixels = [0; 60 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(60, 60, &mut pixels).unwrap();
    let dc = make_dc(&mut gdi, bitmap);
    for handle in [label, gray] {
        user.paint(handle, &mut gdi, dc, |_, _, _| unreachable!())
            .unwrap();
    }
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 2)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(3, 2)), Ok(ColorRef::WHITE));
    let sample = Point::new(2, 18);
    assert_eq!(gdi.get_pixel(dc, sample), Ok(ColorRef::rgb(128, 128, 128)));
    let tint = ColorRef::rgb(20, 74, 152);
    user.set_sys_colors(&[(COLOR_BACKGROUND, tint)]).unwrap();
    user.paint(gray, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    assert_eq!(gdi.get_pixel(dc, sample), Ok(tint));
    assert_eq!(gdi.get_pixel(dc, Point::new(3, 18)), Ok(tint));
}

#[test]
fn hercules_static_fill_uses_the_oem_quarter_intensity_pattern() {
    let mut user = User::new(720, 348);
    let class = user.register_class(b"Panel", Class { procedure: User::def_window_proc }).unwrap();
    let parent = window(&mut user, class, None, Rect::new(0, 0, 32, 32));
    let rect = Rect::new(8, 8, 16, 16);
    let control = user.create_static(StaticSpec {
        parent, rect, text: b"", visible: true, kind: StaticKind::Filled(StaticColor::White),
    }).unwrap();
    user.set_sys_colors(&[(COLOR_WINDOW, ColorRef::rgb(64, 64, 64))]).unwrap();
    let mut pixels = vec![0; 720 * 348];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(720, 348, &mut pixels).unwrap();
    let dc = gdi.create_dc(dcpu32_gdi::DeviceProfile::Hercules, bitmap).unwrap();
    user.paint(control, &mut gdi, dc, |_, _, _| unreachable!()).unwrap();
    for y in rect.top..rect.bottom {
        let row: u8 = if y % 2 == 0 { 0x88 } else { 0x22 };
        for x in rect.left..rect.right {
            let color = if row & (0x80 >> (x % 8)) == 0 { ColorRef::BLACK } else { ColorRef::WHITE };
            assert_eq!(gdi.get_pixel(dc, Point::new(x, y)), Ok(color));
        }
    }
}

#[test]
fn static_output_expands_default_tabs_and_draws_the_nul_terminated_title_without_rect_clipping() {
    let user = User::new(192, 32);
    let mut pixels = [ColorRef::WHITE.raw(); 192 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(192, 32, &mut pixels).unwrap();
    let dc = make_dc(&mut gdi, bitmap);
    let metrics = gdi.text_metrics(dc).unwrap();
    let stop = metrics.average_width as i32 * DEFAULT_TAB_COLUMNS as i32;
    let clip = gdi.clip_box(dc).unwrap();
    assert_eq!(user.draw_static_output(&mut gdi, dc, StaticOutput::Text {
        bounds: Rect::new(2, 1, 180, 2),
        title: b"A\tA\r\nA\0A",
        alignment: TextAlignment::Left,
    }), Ok(true));
    let cell = gdi.text_extent(dc, b"A").unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(2 + stop, 1)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 1 + cell.y)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(2 + cell.x, 1 + cell.y)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.clip_box(dc), Ok(clip));
}

#[test]
fn draw_text_wraps_aligns_and_clips_without_changing_the_dc_clip() {
    let mut pixels = [ColorRef::WHITE.raw(); 60 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(60, 60, &mut pixels).unwrap();
    let dc = make_dc(&mut gdi, bitmap);
    let standing = gdi.clip_box(dc).unwrap();
    let cell = gdi.text_extent(dc, b"A").unwrap();
    let bounds = Rect::new(10, 10, 10 + 2 * cell.x, 10 + 2 * cell.y);
    draw_text(
        &mut gdi,
        dc,
        bounds,
        b"A A\r\nA",
        TextFormat {
            horizontal: TextAlignment::Center,
            word_break: true,
            ..TextFormat::default()
        },
    )
    .unwrap();
    let x = bounds.left + cell.x / 2;
    assert_eq!(gdi.get_pixel(dc, Point::new(x, 10)), Ok(ColorRef::BLACK));
    assert_eq!(
        gdi.get_pixel(dc, Point::new(x, 10 + cell.y)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(
        gdi.get_pixel(dc, Point::new(x, bounds.bottom)),
        Ok(ColorRef::WHITE)
    );
    assert_eq!(gdi.clip_box(dc).unwrap(), standing);

    let narrow = Rect::new(10, 30, 12, 30 + cell.y);
    let mut format = TextFormat {
        single_line: true,
        horizontal: TextAlignment::Right,
        ..TextFormat::default()
    };
    draw_text(&mut gdi, dc, narrow, b"A", format).unwrap();
    assert_eq!(
        gdi.get_pixel(dc, Point::new(narrow.right - cell.x, 30)),
        Ok(ColorRef::WHITE)
    );
    format.clip = false;
    draw_text(&mut gdi, dc, narrow, b"A", format).unwrap();
    assert_eq!(
        gdi.get_pixel(dc, Point::new(narrow.right - cell.x, 30)),
        Ok(ColorRef::BLACK)
    );
}

#[test]
fn draw_text_positions_tabs_before_alignment_and_wrapping() {
    let background = ColorRef::rgb(160, 190, 220);
    let mut pixels = [background.raw(); 112 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(112, 60, &mut pixels).unwrap();
    let dc = make_dc(&mut gdi, bitmap);
    let metrics = gdi.text_metrics(dc).unwrap();
    let cell = gdi.text_extent(dc, b"A").unwrap();
    let average = metrics.average_width as i32;
    let clip = gdi.clip_box(dc).unwrap();
    let mut format = TextFormat {
        tab_columns: NonZeroU32::new(DEFAULT_TAB_COLUMNS),
        ..TextFormat::default()
    };
    draw_text(&mut gdi, dc, Rect::new(2, 2, 100, 12), b"A\tA", format).unwrap();
    let second = 2 + DEFAULT_TAB_COLUMNS as i32 * average;
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 2)), Ok(ColorRef::BLACK));
    assert_eq!(
        gdi.get_pixel(dc, Point::new(second, 2)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(gdi.get_pixel(dc, Point::new(2 + cell.x, 2)), Ok(background));

    format.tab_columns = NonZeroU32::new(3);
    format.horizontal = TextAlignment::Right;
    let tab_width = 3 * average;
    draw_text(&mut gdi, dc, Rect::new(2, 15, 100, 25), b"A\tA", format).unwrap();
    assert_eq!(
        gdi.get_pixel(dc, Point::new(100 - tab_width - cell.x, 15)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(
        gdi.get_pixel(dc, Point::new(100 - cell.x, 15)),
        Ok(ColorRef::BLACK)
    );

    format.horizontal = TextAlignment::Left;
    draw_text(&mut gdi, dc, Rect::new(2, 27, 100, 37), b"\t\tA", format).unwrap();
    assert_eq!(
        gdi.get_pixel(dc, Point::new(2 + 2 * tab_width, 27)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(
        gdi.get_pixel(dc, Point::new(2 + tab_width, 27)),
        Ok(background)
    );

    format.word_break = true;
    draw_text(
        &mut gdi,
        dc,
        Rect::new(2, 40, 2 + tab_width, 58),
        b"A\tA",
        format,
    )
    .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 40)), Ok(ColorRef::BLACK));
    assert_eq!(
        gdi.get_pixel(dc, Point::new(2, 40 + cell.y)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(gdi.clip_box(dc).unwrap(), clip);
}

#[test]
fn draw_text_treats_each_line_break_or_pair_as_one_line() {
    let mut pixels = [ColorRef::WHITE.raw(); 112 * 60];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(112, 60, &mut pixels).unwrap();
    let dc = make_dc(&mut gdi, bitmap);
    let cell = gdi.text_extent(dc, b"A").unwrap();
    draw_text(
        &mut gdi,
        dc,
        Rect::new(2, 1, 100, 40),
        b"A\r\nA\n\rA\rA\nA",
        TextFormat::default(),
    )
    .unwrap();
    for line in 0..5 {
        assert_eq!(
            gdi.get_pixel(dc, Point::new(2, 1 + cell.y * line)),
            Ok(ColorRef::BLACK)
        );
    }
    assert_eq!(
        gdi.get_pixel(dc, Point::new(2, 1 + cell.y * 5)),
        Ok(ColorRef::WHITE)
    );

    let line = b"A\r\nA";
    let width = gdi.text_extent(dc, line).unwrap().x;
    draw_text(
        &mut gdi,
        dc,
        Rect::new(2, 41, 100, 60),
        line,
        TextFormat {
            single_line: true,
            horizontal: TextAlignment::Right,
            ..TextFormat::default()
        },
    )
    .unwrap();
    assert_eq!(
        gdi.get_pixel(dc, Point::new(100 - width, 41)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(
        gdi.get_pixel(dc, Point::new(100 - cell.x, 41)),
        Ok(ColorRef::BLACK)
    );
    assert_eq!(
        gdi.get_pixel(dc, Point::new(100 - cell.x, 41 + cell.y)),
        Ok(ColorRef::WHITE)
    );
}
