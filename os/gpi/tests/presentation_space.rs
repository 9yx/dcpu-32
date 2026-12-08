use dcpu32_gpi::{BoxStyle, Gpi, GpiError, MixMode, Point, Rect, Rgb};

#[test]
fn clipping_preserves_line_phase_position_and_lower_left_origin() {
    let mut buffer = [0; 20];
    let mut ps = Gpi::new(&mut buffer, 5, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_position(Point::new(i32::MIN, 0)).unwrap();
    ps.line(Point::new(i32::MAX, 0)).unwrap();
    assert_eq!(ps.position().x, i32::MAX);
    assert_eq!(&ps.pixels()[15..], &[1; 5]);
    ps.save().unwrap();
    ps.set_clip(Rect::new(1, 1, 3, 3)).unwrap();
    ps.set_position(Point::new(-1, -1)).unwrap();
    ps.poly_line(&[Point::new(2, 2), Point::new(4, 2)]).unwrap();
    assert_eq!(
        ps.pel_at(Point::new(0, 0)),
        Err(GpiError::INVALID_PARAMETER)
    );
    ps.restore(-1).unwrap();
    assert_eq!(ps.position().x, i32::MAX);
    assert_eq!(&ps.pixels()[5..10], &[0, 0, 1, 0, 0]);
    assert_eq!(&ps.pixels()[10..15], &[0, 1, 0, 0, 0]);
}

#[test]
fn cosmetic_dash_phase_crosses_vello_strips_in_both_directions() {
    use dcpu32_gpi::LineStyle;

    const WIDTH: usize = 4200;
    const HEIGHT: usize = 7;
    let a = Point::new(-29, 0);
    let b = Point::new(4231, 6);
    let length = b.x - a.x;
    let palette = [Rgb::BLACK, Rgb::WHITE];
    for (start, end) in [(a, b), (b, a)] {
        let mut pixels = vec![0; WIDTH * HEIGHT];
        let mut ps = Gpi::new(&mut pixels, WIDTH as u32, HEIGHT as u32, &palette).unwrap();
        ps.set_line_style(LineStyle::Dashed { on: 27, off: 11 }).unwrap();
        ps.set_clip(Rect::new(3, 1, 4197, 6)).unwrap();
        ps.set_position(start).unwrap();
        ps.line(end).unwrap();
        assert_eq!(ps.position(), end);
        for (index, &pel) in ps.pixels().iter().enumerate() {
            let x = (index % WIDTH) as i32;
            let y = (HEIGHT - 1 - index / WIDTH) as i32;
            let step = (x - start.x).abs();
            let minor = (step * 6 + length / 2) / length;
            let expected = (3..4197).contains(&x) && (1..6).contains(&y)
                && step % 38 < 27 && y == start.y + (end.y - start.y).signum() * minor;
            assert_eq!(pel, u8::from(expected), "pixel ({x}, {y}) from {start:?}");
        }
    }
}

#[test]
fn gpi_lines_include_the_end_and_mix_a_join_once() {
    let mut surface = [0; 8];
    let mut ps = Gpi::new(&mut surface, 8, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_mix(MixMode::Invert).unwrap();
    let start = Point::new(1, 0);
    let joint = Point::new(5, 0);
    let end = Point::new(3, 0);
    for (grouped, restart, expected) in [
        (false, false, [0, 1, 1, 0, 0, 1, 0, 0]),
        (true, false, [0, 1, 1, 0, 0, 1, 0, 0]),
        (false, true, [0, 1, 1, 0, 0, 0, 0, 0]),
    ] {
        ps.erase();
        ps.set_position(start).unwrap();
        if grouped {
            ps.poly_line(&[joint, end]).unwrap();
        } else {
            ps.line(joint).unwrap();
            if restart {
                ps.set_position(joint).unwrap();
            }
            ps.line(end).unwrap();
        }
        assert_eq!(ps.pixels(), &expected);
        assert_eq!(ps.position(), end);
    }
}

#[test]
fn xor_outline_visits_each_corner_once() {
    let mut pixels = [0; 9];
    let mut ps = Gpi::new(&mut pixels, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_mix(MixMode::Xor).unwrap();
    ps.draw_box(Point::new(2, 2), BoxStyle::Frame).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 1, 1, 0, 1, 1, 1, 1]);
    assert_eq!(ps.position(), Point::new(0, 0));
}

#[test]
fn saved_ps_restores_transform_colour_table_and_region_together() {
    use dcpu32_gpi::region::{Coverage, Region};
    use dcpu32_gpi::transform::MatrixMode;
    let clip = Region::from_rects(&[Rect::new(1, 1, 3, 2), Rect::new(3, 1, 5, 2)]).unwrap();
    assert_eq!(clip.coverage(Rect::new(2, 1, 4, 2)), Coverage::Inside);
    assert_eq!(clip.coverage(Rect::new(2, 0, 4, 2)), Coverage::Partial);
    let mut pixels = [0; 15];
    let mut ps = Gpi::new(&mut pixels, 5, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_clip_region(Some(&clip));
    ps.set_model_transform(&[65536, 0, 0, 0, 65536, 0, 1, 1], MatrixMode::Replace)
        .unwrap();
    ps.set_logical_color(18, Rgb::WHITE).unwrap();
    ps.set_foreground(18).unwrap();
    let id = ps.save().unwrap();
    ps.set_rgb_mode(true);
    ps.set_viewing_transform(&[2 << 16], MatrixMode::Replace)
        .unwrap();
    assert_eq!(ps.to_device(Point::default()).unwrap(), Point::new(2, 1));
    ps.save().unwrap();
    assert!(ps.restore(-3).is_err());
    assert_eq!(ps.save_depth(), 2);
    ps.set_clip_region(None);
    ps.set_logical_color(18, Rgb::BLACK).unwrap();
    ps.restore(id).unwrap();
    assert_eq!(ps.save_depth(), 0);
    ps.set_pel_at(Point::default()).unwrap();
    assert!(ps.pel_at(Point::new(-1, 0)).is_err());
    assert_eq!(ps.pixels()[6], 1);
}

#[test]
fn bitblt_compresses_interior_pels_and_preserves_overlapping_source() {
    use dcpu32_gpi::bitmap::Compression;
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut source = [0; 15];
    source[7] = 1;
    let src = Gpi::new(&mut source, 5, 3, &palette).unwrap();
    let mut pixels = [0; 4];
    let mut dst = Gpi::new(&mut pixels, 4, 1, &palette).unwrap();
    dst.bit_blt(
        Some(&src),
        &[
            Point::default(),
            Point::new(1, 1),
            Point::default(),
            Point::new(5, 3),
        ],
        0xcc,
        Compression::Or,
    )
    .unwrap();
    dst.bit_blt_within(
        &[Point::new(1, 0), Point::new(4, 1), Point::default()],
        0xcc,
        Compression::Ignore,
        &mut [0; 4],
    )
    .unwrap();
    assert_eq!(dst.pixels(), &[1, 1, 0, 0]);
    let partial = [
        Point::default(),
        Point::new(4, 1),
        Point::new(-1, 1),
        Point::new(3, 2),
    ];
    dst.bit_blt(Some(&src), &partial, 0xcc, Compression::Ignore)
        .unwrap();
    assert_eq!(dst.pixels(), &[0, 0, 0, 1]);
    let wide = [
        Point::default(),
        Point::new(1, 1),
        Point::new(i32::MIN, 1),
        Point::new(i32::MAX, 2),
    ];
    dst.bit_blt(Some(&src), &wide, 0xcc, Compression::Or)
        .unwrap();
    assert_eq!(dst.pixels()[0], 1);
    dst.bit_blt(Some(&src), &wide, 0xcc, Compression::And)
        .unwrap();
    assert_eq!(dst.pixels()[0], 0);
}

#[test]
fn bitblt_preserves_exact_rgb_inputs_to_rop3_across_bands() {
    use dcpu32_gpi::{bitmap::Compression, region::Region};

    const WIDTH: usize = 135;
    const HEIGHT: usize = 69;
    const SOURCE_WIDTH: usize = 7;
    const SOURCE_HEIGHT: usize = 5;
    let palette = [
        Rgb::BLACK, Rgb::new(0xb9, 0x33, 0x6a), Rgb::new(0x25, 0x89, 0xe7),
        Rgb::new(0xb9 ^ 0x25, 0x33 ^ 0x89, 0x6a ^ 0xe7),
    ];
    let mut source = [0; SOURCE_WIDTH * SOURCE_HEIGHT];
    for (index, pel) in source.iter_mut().enumerate() {
        *pel = (index % 4) as u8;
    }
    let src = Gpi::new(&mut source, SOURCE_WIDTH as u32, SOURCE_HEIGHT as u32, &palette).unwrap();
    let mut target: Vec<u8> = (0..WIDTH * HEIGHT).map(|i| (i / 3 % 4) as u8).collect();
    let original = target.clone();
    let region = Region::from_rects(&[Rect::new(1, 0, 77, 33), Rect::new(37, 33, 135, 69)]).unwrap();
    let mut dst = Gpi::new(&mut target, WIDTH as u32, HEIGHT as u32, &palette).unwrap();
    dst.set_clip(Rect::new(2, 1, 134, 68)).unwrap();
    dst.set_clip_region(Some(&region));
    dst.bit_blt(
        Some(&src),
        &[Point::default(), Point::new(WIDTH as i32, HEIGHT as i32), Point::new(-1, 0), Point::new(7, 5)],
        0x66,
        Compression::Ignore,
    ).unwrap();
    for (index, &pel) in dst.pixels().iter().enumerate() {
        let x = index % WIDTH;
        let y = HEIGHT - 1 - index / WIDTH;
        let mut expected = original[index];
        let visible = ((2..77).contains(&x) && (1..33).contains(&y))
            || ((37..134).contains(&x) && (33..68).contains(&y));
        if visible {
            let sx = (x * 8 / WIDTH) as i32 - 1;
            let sy = SOURCE_HEIGHT - 1 - y * SOURCE_HEIGHT / HEIGHT;
            if sx >= 0 {
                expected ^= src.pixels()[sy * SOURCE_WIDTH + sx as usize];
            }
        }
        assert_eq!(pel, expected, "pixel ({x}, {y})");
    }
}

#[test]
fn nested_figures_keep_the_alternate_hole_and_consume_the_path() {
    use dcpu32_gpi::path::FillMode;
    let mut pixels = [0; 25];
    let mut ps = Gpi::new(&mut pixels, 5, 5, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.begin_path(1).unwrap();
    ps.draw_box(Point::new(5, 5), BoxStyle::Frame).unwrap();
    ps.set_position(Point::new(1, 1)).unwrap();
    ps.draw_box(Point::new(4, 4), BoxStyle::Frame).unwrap();
    ps.end_path().unwrap();
    assert_eq!(ps.pixels(), &[0; 25]);
    ps.fill_path(1, FillMode::Alternate).unwrap();
    assert_eq!(&ps.pixels()[10..15], &[1, 0, 0, 0, 1]);
    assert!(ps.fill_path(1, FillMode::Winding).is_err());
}

#[test]
fn reverse_coordinate_conversion_preserves_input_on_singular_transform() {
    use dcpu32_gpi::transform::{MatrixMode, Space};
    let mut pixels = [0; 100];
    let mut ps = Gpi::new(&mut pixels, 10, 10, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_page_viewport(Rect::new(2, 3, 22, 33)).unwrap();
    ps.set_default_view(&[65536, 0, 0, 0, 65536, 0, 1, 1], MatrixMode::Replace)
        .unwrap();
    let mut p = [Point::new(2, 1)];
    ps.convert(Space::World, Space::Device, &mut p).unwrap();
    assert_eq!(p, [Point::new(8, 9)]);
    ps.convert(Space::Device, Space::World, &mut p).unwrap();
    assert_eq!(p, [Point::new(2, 1)]);
    ps.set_model_transform(&[0], MatrixMode::Replace).unwrap();
    assert!(ps.convert(Space::Device, Space::World, &mut p).is_err());
    assert_eq!(p, [Point::new(2, 1)]);
}

#[test]
fn static_segment_draw_resets_primitive_attributes_unless_fastchain() {
    use dcpu32_gpi::arc::ArcParams;
    use dcpu32_gpi::segments::{SegmentAttr, SegmentChange, SegmentStore};
    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};
    use dcpu32_gpi::{AM_PRESERVE, LineStyle};

    for (fast, draw_chain) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut pixels = [0; 12];
        let mut ps = Gpi::new(&mut pixels, 4, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut segments = SegmentStore::new();
        segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
        ps.change_segment(&mut segments, SegmentChange::Open(2)).unwrap();
        ps.change_segment(&mut segments, SegmentChange::Close).unwrap();
        segments.set_segment_attr(2, SegmentAttr::FastChain, fast).unwrap();

        let model = MatrixLf([65536, 0, 0, 0, 65536, 0, 3, 7, 1]);
        let pen = Point::new(3, 4);
        let arc = ArcParams { p: 2, q: 3, r: 1, s: 1 };
        ps.set_foreground(6).unwrap();
        ps.set_background(3).unwrap();
        ps.set_line_style(LineStyle::DashDot).unwrap();
        ps.set_line_width_geom(5).unwrap();
        ps.set_position(pen).unwrap();
        ps.set_tag(88).unwrap();
        ps.set_arc_params(arc).unwrap();
        ps.set_char_shear(Point::new(3, 4)).unwrap();
        ps.set_marker_box(25 << 16, 18 << 16).unwrap();
        ps.set_model_transform(&model.0, MatrixMode::Replace).unwrap();
        ps.set_attr_mode(AM_PRESERVE).unwrap();
        let page = ps.query_cp();

        if draw_chain {
            segments.draw_chain(&mut ps).unwrap();
        } else {
            segments.draw_segment(2, &mut ps).unwrap();
        }
        assert_eq!(ps.foreground(), if fast { 6 } else { -3 });
        assert_eq!(ps.background(), if fast { 3 } else { -3 });
        assert_eq!(ps.line_style(), if fast { LineStyle::DashDot } else { LineStyle::Solid });
        assert_eq!(ps.line_width_geom(), if fast { 5 } else { 1 });
        assert_eq!(ps.position(), if fast { pen } else { Point::default() });
        assert_eq!(ps.tag(), if fast { 88 } else { 0 });
        assert_eq!(ps.arc_params(), if fast { arc } else { ArcParams::CIRCLE });
        assert_eq!(ps.char_shear(), if fast { Point::new(3, 4) } else { Point::new(0, 1) });
        assert_eq!(ps.marker_box(), if fast { (25 << 16, 18 << 16) } else { (7 << 16, 7 << 16) });
        assert_eq!(ps.model_transform(), if fast { model } else { MatrixLf::IDENTITY });
        assert_eq!(ps.attr_mode(), AM_PRESERVE);
        assert_eq!(ps.query_cp(), page);
    }
}

#[test]
fn hidden_static_segment_updates_attributes_without_painting() {
    use dcpu32_gpi::segments::{Element, SegmentAttr, SegmentStore};
    use dcpu32_gpi::{DCTL_DISPLAY, LineStyle};

    let mut segments = SegmentStore::new();
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    segments.open(2).unwrap();
    segments.record(Element::Color(-2)).unwrap();
    segments.record(Element::Line(Point::new(1, 0))).unwrap();
    segments.close().unwrap();
    segments.set_segment_attr(2, SegmentAttr::Visible, false).unwrap();
    for fast in [false, true] {
        segments.set_segment_attr(2, SegmentAttr::FastChain, fast).unwrap();
        let mut pixels = [0; 3];
        let mut ps = Gpi::new(&mut pixels, 3, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        ps.set_line_style(LineStyle::Invisible).unwrap();
        ps.set_position(Point::new(2, 0)).unwrap();

        segments.draw_from(2, 2, &mut ps).unwrap();
        assert_eq!(ps.foreground(), -2);
        assert_eq!(ps.position(), Point::new(1, 0));
        assert_eq!(ps.line_style(), if fast { LineStyle::Invisible } else { LineStyle::Solid });
        assert_eq!(ps.pixels(), &[0; 3]);
        assert_eq!(ps.query_draw_control(DCTL_DISPLAY), Ok(1));
    }
}

#[test]
fn picture_chain_priority_controls_the_visible_pel() {
    use dcpu32_gpi::segments::{Element, SegmentStore};
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(dcpu32_gpi::segments::SegmentAttr::Dynamic, false);
    for (id, color) in [(7, -1), (8, -2)] {
        store.open(id).unwrap();
        store.record(Element::Color(color)).unwrap();
        store.record(Element::Pel(Point::default())).unwrap();
        store.close().unwrap();
    }
    let mut pixels = [0];
    let mut ps = Gpi::new(&mut pixels, 1, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    store.draw_chain(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1]);
    store.set_priority(7, 8, true).unwrap();
    assert_eq!(store.query_priority(8, true).unwrap(), Some(7));
    store.draw_from(8, 99, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0]);
}

fn append_met_field(bytes: &mut Vec<u8>, kind: u16, body: &[u8]) {
    bytes.extend(((body.len() + 8) as u16).to_be_bytes());
    bytes.push(0xd3);
    bytes.extend(kind.to_be_bytes());
    bytes.extend([0; 3]);
    bytes.extend(body);
}

#[test]
fn metafile_reads_chunked_os2_110_bitmap_into_the_pmgre_raster_path() {
    use dcpu32_gpi::bitmap::{BitmapInfo, Compression};
    use dcpu32_gpi::metafile::Metafile;

    let name = b"0:1234=>";
    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, &[]);
    append_met_field(&mut bytes, 0xa8fb, name);
    append_met_field(&mut bytes, 0xa8c6, name);
    append_met_field(&mut bytes, 0xa9c6, name);
    append_met_field(&mut bytes, 0xa6fb, &[1, 0, 0, 0, 0, 0, 2, 0, 2]);
    append_met_field(&mut bytes, 0xeefb, &[
        0x91, 1, 0xff, 0x94, 9, 2, 0, 0, 0, 0, 0, 2, 0, 2,
        0x95, 2, 3, 3, 0x96, 1, 1, 0x98, 2, 1, 1, 0x97, 1, 0,
    ]);
    append_met_field(&mut bytes, 0xeefb, &[0xfe, 0x92, 0, 4, 0x80, 0, 0, 0]);
    let last_chunk = bytes.len();
    append_met_field(&mut bytes, 0xeefb, &[0xfe, 0x92, 0, 4, 0x40, 0, 0, 0, 0x93, 0]);
    append_met_field(&mut bytes, 0xa9fb, name);
    append_met_field(&mut bytes, 0xa9a8, &[]);

    let id = 0xde34_120a;
    let mut storage = [0x55; 8];
    {
        let met = Metafile::load(&mut bytes).unwrap();
        assert!(met.read_bitmap(1, &mut [], &mut storage).unwrap().is_none());
        assert!(matches!(met.read_bitmap(id, &mut [], &mut storage[..7]), Err(GpiError::CAPACITY)));
        let bitmap = met.read_bitmap(id, &mut [], &mut storage).unwrap().unwrap();
        assert!(bitmap.parameters() == BitmapInfo { width: 2, height: 2, bits: 1 });
        let mut pixels = [0; 4];
        let mut ps = Gpi::new(&mut pixels, 2, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        ps.set_foreground(-2).unwrap();
        ps.set_background(0).unwrap();
        let corners = [Point::default(), Point::new(2, 2), Point::default(), Point::new(2, 2)];
        ps.wc_bit_blt(Some(&bitmap), &corners, 0xcc, Compression::Ignore).unwrap();
        assert_eq!(ps.pixels(), &[0, 1, 1, 0]);
    }
    bytes[last_chunk + 11] = 5;
    storage.fill(0x55);
    let met = Metafile::load(&mut bytes).unwrap();
    assert!(matches!(met.read_bitmap(id, &mut [], &mut storage), Err(GpiError::INVALID_PARAMETER)));
    assert_eq!(storage, [0x55; 8]);
}

#[test]
fn metafile_bitmap_uses_the_referenced_color_table() {
    use dcpu32_gpi::bitmap::Compression;
    use dcpu32_gpi::metafile::Metafile;

    let name = b"01000000";
    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, &[]);
    append_met_field(&mut bytes, 0xa8fb, name);
    append_met_field(&mut bytes, 0xa8c6, name);
    append_met_field(&mut bytes, 0xa877, name);
    append_met_field(&mut bytes, 0xb077, &[0, 0, 1]);
    let palette_field = bytes.len();
    let mut table = vec![0, 0, 2, 17, 1, 0, 1, 0, 0, 0, 8, 8, 8, 3, 0, 0, 0, 0, 0, 255];
    table.extend([53, 1, 0, 1, 0, 0, 2, 8, 8, 8, 3, 255, 0, 0]);
    table.extend([0; 39]);
    append_met_field(&mut bytes, 0xb077, &table);
    append_met_field(&mut bytes, 0xa977, name);
    append_met_field(&mut bytes, 0xa9c6, name);
    append_met_field(&mut bytes, 0xa6fb, &[1, 0, 0, 0, 0, 0, 1, 0, 2]);
    append_met_field(&mut bytes, 0xeefb, &[
        0x91, 1, 0xff, 0x94, 9, 2, 0, 0, 0, 0, 0, 1, 0, 2,
        0x95, 2, 3, 3, 0x96, 1, 4, 0x98, 2, 1, 4, 0x97, 1, 2,
    ]);
    append_met_field(&mut bytes, 0xeefb, &[0xfe, 0x92, 0, 4, 0x12, 0, 0, 0, 0x93, 0]);
    append_met_field(&mut bytes, 0xa9fb, name);
    append_met_field(&mut bytes, 0xa8bb, name);
    append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4]);
    let order = [
        0xd2, 4, 0, 0, 0, 0,
        0xd6, 38, 0, 0, 0xcc, 0, 1, 0, 0, 0, 2, 0, 0, 0,
        0, 0, 0, 0, 2, 0, 1, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0,
        0x49, 0,
    ];
    let order_tag = bytes.len() + 8 + 6 + 6;
    append_met_field(&mut bytes, 0xeebb, &order[..26]);
    append_met_field(&mut bytes, 0xeebb, &order[26..]);
    append_met_field(&mut bytes, 0xa9bb, name);
    append_met_field(&mut bytes, 0xa9a8, &[]);

    let red = Rgb::new(255, 0, 0);
    let blue = Rgb::new(0, 0, 255);
    let mut storage = [0; 4];
    let mut palette = [Rgb::BLACK; 16];
    {
        let met = Metafile::load(&mut bytes).unwrap();
        let bitmap = met.read_bitmap(1, &mut palette, &mut storage).unwrap().unwrap();
        let mut pixels = [0; 2];
        let screen_colors = [Rgb::BLACK, red, blue];
        let mut ps = Gpi::new(&mut pixels, 2, 1, &screen_colors).unwrap();
        let corners = [Point::default(), Point::new(2, 1), Point::default(), Point::new(2, 1)];
        ps.wc_bit_blt(Some(&bitmap), &corners, 0xcc, Compression::Ignore).unwrap();
        assert_eq!(ps.pixels(), &[1, 2]);
        ps.erase();
        assert_eq!(met.play(&mut ps, &mut [0; 49]), Err(GpiError::CAPACITY));
        assert_eq!(ps.pixels(), &[0, 0]);
        let mut segments = dcpu32_gpi::segments::SegmentStore::new();
        for load in [1, 4] {
            let mut request = dcpu32_gpi::metafile::PlayMetafile {
                printer: None, options: &[0, load],
                renumbered_segments: None,
                description: &mut [],
                scratch: &mut [0; 50],
            };
            ps.erase();
            met.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
            assert_eq!(ps.pixels(), &[1, 2]);
        }
    }
    bytes[order_tag] = 7;
    let mut pixels = [0; 2];
    let screen_colors = [Rgb::BLACK, red, blue];
    let mut ps = Gpi::new(&mut pixels, 2, 1, &screen_colors).unwrap();
    let mut met = Metafile::load(&mut bytes).unwrap();
    assert_eq!(met.play(&mut ps, &mut [0; 50]), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.pixels(), &[0, 0]);
    met.set_bits(order_tag, &[1]).unwrap();
    met.set_bits(palette_field + 8 + 26, &[3]).unwrap();
    storage.fill(0x55);
    palette.fill(Rgb::WHITE);
    assert_eq!(met.play(&mut ps, &mut [0; 50]), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.pixels(), &[0, 0]);
    assert!(matches!(met.read_bitmap(1, &mut palette, &mut storage), Err(GpiError::INVALID_PARAMETER)));
    assert_eq!(storage, [0x55; 4]);
    assert!(palette.iter().all(|&rgb| rgb == Rgb::WHITE));
}

#[test]
fn recorder_embeds_bitmap_snapshots_before_their_graphics_object() {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo, Compression};
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile, Recorder};
    use dcpu32_gpi::segments::{DrawMode, SegmentStore};

    let red = Rgb::new(255, 0, 0);
    let blue = Rgb::new(0, 0, 255);
    let black = Rgb::BLACK;
    let colors = [black, red, blue, Rgb::WHITE];
    let mut file = vec![0; 36_000];
    let mut recorder = Recorder::begin(&mut file).unwrap();
    {
        let mut palette = [black; 256];
        palette[81] = red;
        palette[255] = blue;
        let mut raster = vec![0; 128 * 260];
        raster[..2].copy_from_slice(&[81, 255]);
        let bitmap = Bitmap::new(BitmapInfo { width: 128, height: 260, bits: 8 }, &palette, &raster).unwrap();
        let target = [Point::default(), Point::new(2, 1), Point::default(), Point::new(2, 1)];
        recorder.wc_bit_blt(Some(&bitmap), &target, 0xcc, Compression::Ignore).unwrap();
    }
    let mono = Bitmap::new(BitmapInfo { width: 1, height: 1, bits: 1 }, &[], &[0x80, 0, 0, 0]).unwrap();
    let target = [Point::new(2, 0), Point::new(3, 1), Point::default(), Point::new(1, 1)];
    recorder.wc_bit_blt(Some(&mono), &target, 0xcc, Compression::Ignore).unwrap();
    let encoded = recorder.finish().unwrap();
    let mut reopened = encoded.bytes().to_vec();
    let met = Metafile::load(&mut reopened).unwrap();
    let mut output = [0; 3];
    let mut ps = Gpi::new(&mut output, 3, 1, &colors).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_background(0).unwrap();
    let mut scratch = vec![0; 128 * 260 + 108];
    let mut segments = SegmentStore::new();
    let mut request = PlayMetafile {
        printer: None, options: &[], renumbered_segments: None, description: &mut [], scratch: &mut scratch,
    };
    for mode in [DrawMode::Draw, DrawMode::Retain, DrawMode::DrawAndRetain] {
        ps.erase();
        segments.set_draw_mode(mode).unwrap();
        met.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
        assert_eq!(ps.pixels(), if mode.draws() { &[1, 2, 3] } else { &[0, 0, 0] }, "{mode:?}");
    }
}

#[test]
fn recorder_can_continue_after_a_bitmap_does_not_fit() {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo, Compression};
    use dcpu32_gpi::metafile::Recorder;

    let mono = Bitmap::new(BitmapInfo { width: 1, height: 1, bits: 1 }, &[], &[0x80, 0, 0, 0]).unwrap();
    let mut file = [0; 128];
    let mut recorder = Recorder::begin(&mut file).unwrap();
    recorder.set_pel(Point::new(1, 0)).unwrap();
    let target = [Point::default(), Point::new(1, 1), Point::default(), Point::new(1, 1)];
    assert_eq!(recorder.wc_bit_blt(Some(&mono), &target, 0xcc, Compression::Ignore), Err(GpiError::CAPACITY));
    recorder.set_pel(Point::new(2, 0)).unwrap();
    let met = recorder.finish().unwrap();
    let mut output = [0; 3];
    let mut ps = Gpi::new(&mut output, 3, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    met.play(&mut ps, &mut [0; 24]).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 1]);
}

#[test]
fn metafile_output_follows_the_hdc_through_disassociation() {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo, Compression};
    use dcpu32_gpi::device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::segments::SegmentStore;

    let mut storage = [0; 1088];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(4, 2);
    let mut request = MetafileOpen { storage: Some(&mut storage), description: b"HDC output" };
    assert_eq!(dc.open_metafile(&mut request), Err(GpiError::INVALID_HANDLE));
    assert!(request.storage.is_some());
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: None, size, colors: &[] }).unwrap();
    dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    dc.open_metafile(&mut request).unwrap();
    assert!(request.storage.is_none());
    {
        let ps = dc.presentation().unwrap();
        let bitmap = Bitmap::new(BitmapInfo { width: 1, height: 1, bits: 1 }, &[], &[0x80, 0, 0, 0]).unwrap();
        let points = [Point::new(2, 0), Point::new(3, 1), Point::default(), Point::new(1, 1)];
        ps.wc_bit_blt(Some(&bitmap), &points, 0xcc, Compression::Ignore).unwrap();
        ps.set_foreground(-2).unwrap();
        ps.set_position(Point::new(0, 1)).unwrap();
        ps.line(Point::new(2, 1)).unwrap();
        ps.set_pel_at(Point::new(3, 1)).unwrap();
    }
    let mut segments = SegmentStore::new();
    assert_eq!(dc.close(), Err(GpiError::INVALID_HANDLE));
    dc.associate(None, &mut segments).unwrap();
    let met = dc.close_metafile().unwrap();
    assert!(dc.close_metafile().is_err());
    dc.destroy(None).unwrap();
    dc.close().unwrap();
    assert_eq!(&met.bytes()[18..29], &[5, 0x18, 3, 0x0c, 0, 6, 1, 3, 0xaa, 3, 0x52]);
    let mut desc = [0; 16];
    assert_eq!(met.query_description(&mut desc).unwrap(), 11);
    assert_eq!(&desc[..11], b"HDC output\0");
    let mut output = [0; 8];
    let mut ps = Gpi::new(&mut output, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    met.play(&mut ps, &mut [0; 200]).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 1, 1, 0, 0, 1, 0]);
}

#[test]
fn metafile_device_open_and_close_manage_the_document() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::metafile::GraphicsDescriptorInfo;

    let mut storage = [0; 832];
    let mut short = [0; 95];
    let mut header_only = [0; 96];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(4, 1);
    let mut too_short = DeviceOpen { pixels: Some(&mut short), size, colors: &[] };
    assert_eq!(dc.open(OD_METAFILE, &mut too_short), Err(GpiError::CAPACITY));
    assert!(too_short.pixels.is_some());
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut header_only), size, colors: &[] }).unwrap();
    assert!(matches!(dc.create(size, GPIA_ASSOC | PU_PELS), Err(GpiError::CAPACITY)));
    assert!(dc.presentation().is_none());
    dc.close().unwrap();
    dc.close_metafile().unwrap();
    let mut request = DeviceOpen { pixels: Some(&mut storage), size, colors: &[] };
    assert_eq!(dc.open(9, &mut request), Err(GpiError::UNSUPPORTED));
    assert!(request.pixels.is_some());
    dc.open(OD_METAFILE, &mut request).unwrap();
    assert!(request.pixels.is_none());
    dc.create(size, GPIA_ASSOC | PU_PELS).unwrap().set_pel_at(Point::new(2, 0)).unwrap();
    dc.destroy(None).unwrap();
    dc.close().unwrap();
    assert!(device.capabilities().is_none());
    assert_eq!(dc.open(OD_METAFILE, &mut request), Err(GpiError::INVALID_HANDLE));
    let met = dc.close_metafile().unwrap();
    let mut info = GraphicsDescriptorInfo::default();
    assert_eq!(met.query_graphics_descriptor(&mut info), Ok(true));
    assert_eq!(info.ps_options, GPIF_LONG | PU_PELS);
    assert_eq!(info.upper_right, size);
    dc.open(OD_METAFILE, &mut request).unwrap();
    dc.close().unwrap();

    let mut output = [0; 4];
    let mut ps = Gpi::new(&mut output, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    met.play(&mut ps, &mut [0; 116]).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 1, 0]);
}

#[test]
fn metafile_device_escapes_preserve_binary_payload_and_drawing_order() {
    use dcpu32_gpi::device::{DeviceEscape, DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::metafile::{GraphicsDescriptorInfo, Metafile};

    fn submit<'a>(device: &NativeDc<'a>, code: i32, input: &[u8], presentation: Option<&mut Gpi<'a>>) -> i32 {
        let mut output = [0x55; 4];
        let mut data = DeviceEscape { input, output: &mut output, written: usize::MAX, presentation };
        let status = device.escape(code, &mut data);
        assert_eq!(data.written, usize::MAX);
        assert_eq!(output, [0x55; 4]);
        status
    }

    let mut storage = [0; 1536];
    let mut slot = None;
    let device = NativeDc::default();
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(4, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    assert_eq!(submit(&device, 8150, &[], None), 0);
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_pel_at(Point::new(1, 0)).unwrap();
    assert_eq!(submit(&device, 16303, &[0xab, 0x80, 0, 0x99, 0x78], Some(ps)), 0);
    assert_eq!(submit(&device, 24450, &[], None), 0);
    assert_eq!(submit(&device, 32600, &[], None), -1);
    assert_eq!(submit(&device, 40960, &[0; 1536], dc.presentation()), -1);
    dc.set_metafile_recording(false).unwrap();
    assert_eq!(submit(&device, 16300, &[], dc.presentation()), 0);
    dc.presentation().unwrap().set_pel_at(Point::new(2, 0)).unwrap();
    dc.set_metafile_recording(true).unwrap();
    dc.presentation().unwrap().set_pel_at(Point::new(3, 0)).unwrap();
    let met = dc.close_metafile().unwrap();
    let mut descriptor = GraphicsDescriptorInfo::default();
    assert_eq!(met.query_graphics_descriptor(&mut descriptor), Ok(true));
    assert_eq!(descriptor.upper_right, size);
    let before_association = [0xfe, 0xd5, 0, 10, 0, 0x13, 0xd6, 0x1f, 0, 0, 0, 0, 0, 0];
    let between_pels = [
        0xfe, 0xd5, 0, 15, 0, 0x13, 0xaf, 0x3f, 0, 0, 5, 0, 0, 0, 0xab, 0x80, 0, 0x99, 0x78,
    ];
    let first = met.bytes().windows(before_association.len()).position(|bytes| bytes == before_association).unwrap();
    let second = met.bytes().windows(between_pels.len()).position(|bytes| bytes == between_pels).unwrap();
    let pel = |x| met.bytes().windows(12)
        .position(|bytes| bytes == [0xd5, 10, 0x80, 1, x, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    assert!(first < pel(1) && pel(1) < second && second < pel(3));
    assert!(met.bytes().windows(14).any(|bytes| bytes == [
        0xfe, 0xd5, 0, 10, 0, 0x13, 0xac, 0x3f, 0, 0, 0, 0, 0, 0,
    ]));
    assert_eq!(met.bytes().windows(6).filter(|bytes| bytes[..3] == [0xfe, 0xd5, 0]
        && bytes[4..] == [0, 0x13]).count(), 3);
    let mut pixels = [0; 4];
    let mut playback = Gpi::new(&mut pixels, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    met.play(&mut playback, &mut [0; 768]).unwrap();
    assert_eq!(playback.pixels(), &[0, 1, 0, 1]);
    let mut broken = met.bytes().to_vec();
    broken[second + 10] = 6;
    let broken = Metafile::load(&mut broken).unwrap();
    assert_eq!(broken.play(&mut playback, &mut [0; 768]), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(playback.pixels(), &[0, 1, 0, 1]);
}

#[test]
fn metafile_association_resumes_recording_with_current_attributes() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::{metafile::PlayMetafile, segments::SegmentStore};
    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};

    let mut storage = [0; 1088];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(6, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    ps.set_cp(437).unwrap();

    dc.set_metafile_recording(false).unwrap();
    dc.set_metafile_recording(false).unwrap();
    let ps = dc.presentation().unwrap();
    ps.set_cp(500).unwrap();
    ps.set_pel_at(Point::new(1, 0)).unwrap();
    ps.set_foreground(-1).unwrap();
    ps.set_pel_at(Point::new(3, 0)).unwrap();
    ps.set_position(Point::new(3, 0)).unwrap();
    let mut model = MatrixLf::IDENTITY;
    model.0[6] = 1;
    ps.set_model_transform(&model.0, MatrixMode::Replace).unwrap();
    dc.set_metafile_recording(true).unwrap();
    dc.set_metafile_recording(true).unwrap();
    dc.presentation().unwrap().line(Point::new(5, 0)).unwrap();
    let metafile = dc.close_metafile().unwrap();

    let mut reader = metafile.first_graphics_data().unwrap();
    let mut orders = Vec::new();
    let mut bytes = [0; 32];
    while let Some(count) = reader.read(&mut bytes).unwrap() {
        orders.extend_from_slice(&bytes[..count]);
    }
    assert_eq!(&orders[..16], &[0x70, 0x0e, 0, 0, 0, 0, 0x70, 0, 0, 104, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&orders[16..26], &[0xfe, 0xd5, 0, 6, 6, 0, 1, 0, 0, 0]);
    assert_eq!(&orders[26..36], &[0xfe, 0xd5, 0, 6, 8, 0, 0x52, 3, 0, 0]);
    assert_eq!(&orders[110..120], &[0xfe, 0xd5, 0, 6, 8, 0, 0xb5, 1, 0, 0]);
    let second = &orders[16 + 104..];
    assert_eq!(&second[..8], &orders[..8]);
    assert_eq!(usize::from(u16::from_be_bytes([second[8], second[9]])), second.len() - 16);
    assert_eq!(&second[14..16], &[0, 0]);
    assert_eq!(&second[26..36], &[0xfe, 0xd5, 0, 6, 8, 0, 0xf4, 1, 0, 0]);
    let mut output = [0, 0, 0, 1, 1, 1];
    let mut ps = Gpi::new(&mut output, 6, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 3], renumbered_segments: None, description: &mut [], scratch: &mut [0; 336],
    };
    metafile.play_with_options(&mut ps, &mut SegmentStore::new(), &mut request).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 0, 1, 0, 0]);
    assert_eq!(ps.query_cp(), 500);
}

#[test]
fn metafile_display_control_gates_drawing_across_recording_phases() {
    use dcpu32_gpi::device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::{segments::SegmentStore, DCTL_DISPLAY};

    let segments = SegmentStore::new();
    let mut storage = [0; 1152];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(4, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: None, size, colors: &[] }).unwrap();
    dc.create(size, GPIA_ASSOC | PU_PELS).unwrap().set_draw_control(&segments, DCTL_DISPLAY, 0).unwrap();
    dc.open_metafile(&mut MetafileOpen { storage: Some(&mut storage), description: b"" }).unwrap();
    let ps = dc.presentation().unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    ps.set_draw_control(&segments, DCTL_DISPLAY, 1).unwrap();
    ps.set_pel_at(Point::new(1, 0)).unwrap();
    dc.set_metafile_recording(false).unwrap();
    dc.presentation().unwrap().set_draw_control(&segments, DCTL_DISPLAY, 0).unwrap();
    dc.set_metafile_recording(true).unwrap();
    let ps = dc.presentation().unwrap();
    ps.set_pel_at(Point::new(2, 0)).unwrap();
    ps.set_draw_control(&segments, DCTL_DISPLAY, 1).unwrap();
    ps.set_pel_at(Point::new(3, 0)).unwrap();
    ps.set_draw_control(&segments, DCTL_DISPLAY, 0).unwrap();
    let mut metafile = dc.close_metafile().unwrap();

    let mut output = [0; 4];
    let mut replay = Gpi::new(&mut output, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    metafile.play(&mut replay, &mut [0; 368]).unwrap();
    assert_eq!(replay.pixels(), &[0, 1, 0, 1]);
    assert_eq!(replay.query_draw_control(DCTL_DISPLAY), Ok(0));
    let display = [0xfe, 0xd5, 0, 6, 6, 0];
    let offset = metafile.bytes().windows(display.len()).position(|order| order == display).unwrap() + display.len();
    metafile.set_bits(offset, &[2]).unwrap();
    replay.erase();
    assert_eq!(metafile.play(&mut replay, &mut [0; 368]), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(replay.pixels(), &[0; 4]);
}

#[test]
fn metafile_original_view_restores_graphics_field_and_default_view() {
    use dcpu32_gpi::device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::metafile::PlayMetafile;
    use dcpu32_gpi::segments::SegmentStore;
    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};

    let mut storage = [0; 1280];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(12, 1);
    let translation = |x| {
        let mut matrix = MatrixLf::IDENTITY;
        matrix.0[6] = x;
        matrix.0
    };
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: None, size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.set_graphics_field(Rect::new(3, 0, 10, 1)).unwrap();
    ps.set_default_view(&translation(2), MatrixMode::Replace).unwrap();
    dc.open_metafile(&mut MetafileOpen { storage: Some(&mut storage), description: b"" }).unwrap();
    let ps = dc.presentation().unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    ps.set_pel_at(Point::new(1, 0)).unwrap();
    ps.set_default_view(&translation(1), MatrixMode::Add).unwrap();
    ps.set_graphics_field(Rect::new(5, 0, 10, 1)).unwrap();
    ps.set_pel_at(Point::new(1, 0)).unwrap();
    ps.set_pel_at(Point::new(2, 0)).unwrap();
    dc.set_metafile_recording(false).unwrap();
    let ps = dc.presentation().unwrap();
    ps.set_default_view(&translation(6), MatrixMode::Replace).unwrap();
    ps.set_graphics_field(Rect::new(7, 0, 12, 1)).unwrap();
    dc.set_metafile_recording(true).unwrap();
    let ps = dc.presentation().unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    ps.set_pel_at(Point::new(1, 0)).unwrap();
    loop {
        match ps.set_pel_at(Point::new(1, 0)) {
            Ok(()) => (),
            Err(GpiError::CAPACITY) => break,
            Err(error) => panic!("unexpected recording error: {error:?}"),
        }
    }
    assert_eq!(ps.set_graphics_field(Rect::new(0, 0, 1, 1)), Err(GpiError::CAPACITY));
    assert_eq!(ps.graphics_field(), Rect::new(7, 0, 12, 1));
    assert_eq!(ps.set_default_view(&translation(1), MatrixMode::Add), Err(GpiError::CAPACITY));
    assert_eq!(ps.default_view().0, translation(6));
    let metafile = dc.close_metafile().unwrap();

    let mut output = [0; 12];
    let mut replay = Gpi::new(&mut output, 12, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    replay.set_default_view(&translation(1), MatrixMode::Replace).unwrap();
    replay.set_graphics_field(Rect::new(1, 0, 4, 1)).unwrap();
    let mut scratch = [0; 640];
    metafile.play(&mut replay, &mut scratch).unwrap();
    assert_eq!(replay.pixels(), &[0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0]);

    let mut output = [0; 12];
    let mut replay = Gpi::new(&mut output, 12, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut request = PlayMetafile {
        printer: None, options: &[0, 4], renumbered_segments: None, description: &mut [], scratch: &mut scratch,
    };
    metafile.play_with_options(&mut replay, &mut SegmentStore::new(), &mut request).unwrap();
    assert_eq!(replay.pixels(), &[0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 0]);
    assert_eq!(replay.graphics_field(), Rect::new(7, 0, 12, 1));
    assert_eq!(replay.default_view().0, translation(6));
}

#[test]
fn metafile_segment_length_spans_fields_and_uses_the_high_word() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};

    let count = usize::from(u16::MAX) / 12 + 1;
    let mut storage = vec![0; count * 20 + 960];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(2, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    for _ in 0..count {
        ps.set_pel_at(Point::default()).unwrap();
    }
    let metafile = dc.close_metafile().unwrap();
    let mut reader = metafile.first_graphics_data().unwrap();
    let mut header = [0; 16];
    assert_eq!(reader.read(&mut header), Ok(Some(16)));
    assert_eq!(header, [0x70, 0x0e, 0, 0, 0, 0, 0x70, 0, 0, 84, 0, 0, 0, 0, 0, 1]);
    let mut page = [0; 10];
    assert_eq!(reader.read(&mut page), Ok(Some(10)));
    assert_eq!(reader.read(&mut page), Ok(Some(10)));
    let mut view = [0; 56];
    assert_eq!(reader.read(&mut view), Ok(Some(56)));
    let mut order = [0; 12];
    for _ in 0..count {
        assert_eq!(reader.read(&mut order), Ok(Some(12)));
        assert_eq!(order[0], 0xd5);
    }
    assert_eq!(reader.read(&mut order), Ok(None));
}

#[test]
fn metafile_resume_capacity_failure_keeps_previous_orders() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};

    let mut storage = [0; 844];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(2, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    dc.create(size, GPIA_ASSOC | PU_PELS).unwrap().set_pel_at(Point::default()).unwrap();
    dc.set_metafile_recording(false).unwrap();
    assert_eq!(dc.set_metafile_recording(true), Err(GpiError::CAPACITY));
    dc.presentation().unwrap().set_pel_at(Point::new(1, 0)).unwrap();
    let metafile = dc.close_metafile().unwrap();
    let mut order = [0; 16];
    let mut reader = metafile.first_graphics_data().unwrap();
    assert_eq!(reader.read(&mut order), Ok(Some(16)));
    assert_eq!(order, [0x70, 0x0e, 0, 0, 0, 0, 0x70, 0, 0, 88, 0, 0, 0, 0, 0, 0]);
    assert_eq!(reader.read(&mut order[..10]), Ok(Some(10)));
    assert_eq!(reader.read(&mut order[..10]), Ok(Some(10)));
    assert_eq!(reader.read(&mut [0; 56]), Ok(Some(56)));
    assert_eq!(reader.read(&mut order), Ok(Some(12)));
    assert_eq!(order[0], 0xd5);
    assert_eq!(reader.read(&mut order), Ok(None));
}

#[test]
fn metafile_output_preserves_line_phase_and_paint_attributes() {
    use dcpu32_gpi::device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::{LineStyle, MixMode, AM_NOPRESERVE, AM_PRESERVE};

    let draw = |ps: &mut Gpi<'_>| {
        ps.set_foreground(-2).unwrap();
        ps.set_attr_mode(AM_PRESERVE).unwrap();
        ps.set_current_position(Point::new(8, 1)).unwrap();
        ps.pop_attributes(1).unwrap();
        ps.set_attr_mode(AM_NOPRESERVE).unwrap();
        ps.line(Point::new(6, 1)).unwrap();
        ps.set_line_style(LineStyle::ShortDash).unwrap();
        ps.set_position(Point::default()).unwrap();
        ps.line(Point::new(2, 0)).unwrap();
        ps.line(Point::new(9, 0)).unwrap();
        let pel = Point::new(0, 1);
        ps.set_pel_at(pel).unwrap();
        ps.set_attr_mode(AM_PRESERVE).unwrap();
        ps.set_mix(MixMode::Xor).unwrap();
        ps.set_pel_at(pel).unwrap();
        ps.pop_attributes(1).unwrap();
        ps.set_pel_at(Point::new(1, 1)).unwrap();
        ps.set_pel_at(Point::new(1, 1)).unwrap();
    };
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut expected = [0; 20];
    let mut direct = Gpi::new(&mut expected, 10, 2, &palette).unwrap();
    direct.set_position(Point::new(4, 1)).unwrap();
    draw(&mut direct);
    assert_eq!(&direct.pixels()[10..], &[1, 1, 1, 0, 0, 1, 1, 1, 0, 0]);
    assert_eq!(&direct.pixels()[..2], &[0, 1]);
    assert_eq!(&direct.pixels()[4..7], &[1, 1, 1]);

    let mut storage = [0; 960];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(10, 2);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: None, size, colors: &[] }).unwrap();
    dc.create(size, GPIA_ASSOC | PU_PELS).unwrap().set_position(Point::new(4, 1)).unwrap();
    dc.open_metafile(&mut MetafileOpen { storage: Some(&mut storage), description: b"" }).unwrap();
    draw(dc.presentation().unwrap());
    dc.destroy(None).unwrap();
    dc.close().unwrap();
    let met = dc.close_metafile().unwrap();
    let mut actual = [0; 20];
    let mut replay = Gpi::new(&mut actual, 10, 2, &palette).unwrap();
    met.play(&mut replay, &mut [0; 248]).unwrap();
    assert_eq!(replay.pixels(), direct.pixels());
}

#[test]
fn metafile_output_preserves_line_width_end_and_join() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::AM_PRESERVE;

    let mut storage = [0; 832];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(1, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    assert!(ps.set_line_width(0x18000).unwrap());
    ps.set_line_width_geom(0x12345).unwrap();
    ps.set_line_end(2).unwrap();
    ps.set_line_join(3).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    assert_eq!(ps.set_line_width(0x18001), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.line_width(), 0x18000);
    assert_eq!(ps.pop_attributes(1), Err(GpiError::INVALID_PARAMETER));
    ps.set_line_join(2).unwrap();
    ps.pop_attributes(1).unwrap();
    dc.destroy(None).unwrap();
    dc.close().unwrap();
    let met = dc.close_metafile().unwrap();

    let mut raster = [0];
    let mut ps = Gpi::new(&mut raster, 1, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    met.play(&mut ps, &mut [0; 116]).unwrap();
    assert_eq!((ps.line_width(), ps.line_width_geom(), ps.line_end(), ps.line_join()), (0x18000, 0x12345, 2, 3));
}

#[test]
fn metafile_output_replays_closed_and_open_contours() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::path::FillMode;

    let draw = |ps: &mut Gpi<'_>| {
        ps.set_foreground(-2).unwrap();
        ps.set_pel_at(Point::default()).unwrap();
        ps.set_line_width_geom(2).unwrap();
        ps.set_line_end(2).unwrap();
        ps.set_line_join(3).unwrap();
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(2, 3)).unwrap();
        ps.line(Point::new(6, 3)).unwrap();
        ps.line(Point::new(6, 7)).unwrap();
        ps.end_path().unwrap();
        ps.stroke_path(1, 0).unwrap();
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(8, 3)).unwrap();
        ps.line(Point::new(11, 3)).unwrap();
        ps.line(Point::new(11, 7)).unwrap();
        ps.line(Point::new(8, 7)).unwrap();
        ps.close_figure().unwrap();
        ps.end_path().unwrap();
        ps.fill_path(1, FillMode::Winding).unwrap();
    };
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut expected = [0; 120];
    let mut direct = Gpi::new(&mut expected, 12, 10, &palette).unwrap();
    draw(&mut direct);
    assert_eq!(direct.pel_at(Point::new(4, 3)), Ok(Rgb::WHITE));
    assert_eq!(direct.pel_at(Point::new(9, 5)), Ok(Rgb::WHITE));

    let mut storage = [0; 1088];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(12, 10);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    draw(dc.create(size, GPIA_ASSOC | PU_PELS).unwrap());
    dc.destroy(None).unwrap();
    dc.close().unwrap();
    let mut met = dc.close_metafile().unwrap();
    let mut actual = [0; 120];
    let mut replay = Gpi::new(&mut actual, 12, 10, &palette).unwrap();
    met.play(&mut replay, &mut [0; 248]).unwrap();
    assert_eq!(replay.pixels(), direct.pixels());

    let close = met.bytes().windows(2).position(|order| order == [0x7d, 0]).unwrap();
    met.set_bits(close, &[0x7f]).unwrap();
    replay.erase();
    assert_eq!(met.play(&mut replay, &mut [0; 248]), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(replay.pixels(), &[0; 120]);
}

#[test]
fn metafile_records_and_replays_clip_path_selection_and_reset() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::path::{ClipPath, FillMode};

    let size = Point::new(12, 10);
    let outside = Point::new(4, 5);
    let boundary = Point::new(8, 6);
    let reset_pel = Point::new(2, 1);
    for reset in [false, true] {
        let mut bytes = [0; 1536];
        let device = NativeDc::default();
        let mut slot = None;
        let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
        dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut bytes), size, colors: &[] }).unwrap();
        let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
        ps.set_foreground(-2).unwrap();
        ps.set_pel_at(Point::default()).unwrap();
        assert!(ps.set_clip_path(1, FillMode::Alternate, None).is_err());
        for (lower, upper, mode) in [
            (Point::new(3, 2), Point::new(8, 6), FillMode::Alternate),
            (Point::new(5, 4), Point::new(10, 8), FillMode::Winding),
        ] {
            ps.begin_path(1).unwrap();
            ps.set_position(lower).unwrap();
            ps.line(Point::new(upper.x, lower.y)).unwrap();
            ps.line(upper).unwrap();
            ps.line(Point::new(lower.x, upper.y)).unwrap();
            ps.end_path().unwrap();
            ps.set_clip_path(1, mode, None).unwrap();
        }
        ps.set_pel_at(outside).unwrap();
        ps.set_pel_at(boundary).unwrap();
        if reset {
            ps.set_clip_path(0, FillMode::Alternate, None).unwrap();
            ps.set_pel_at(reset_pel).unwrap();
        }
        dc.destroy(None).unwrap();
        dc.close().unwrap();
        let met = dc.close_metafile().unwrap();
        for flags in [4, 6] {
            assert!(met.bytes().windows(8).any(|order| order == [0xb4, 6, flags, 0, 1, 0, 0, 0]));
        }
        assert_eq!(met.bytes().windows(8).any(|order| order == [0xb4, 6, 0, 0, 0, 0, 0, 0]), reset);

        let mut clip_storage = core::array::from_fn::<_, 2, _>(|_| ClipPath::default());
        let mut pixels = [0; 120];
        let mut replay = Gpi::new(&mut pixels, 12, 10, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut scratch = [0; 512];
        assert_eq!(met.play(&mut replay, &mut scratch), Err(GpiError::CAPACITY));
        assert_eq!(replay.pel_at(Point::default()), Ok(Rgb::BLACK));
        replay.provide_metafile_clip_storage(&mut clip_storage);
        met.play(&mut replay, &mut scratch).unwrap();
        assert_eq!(replay.pel_at(boundary), Ok(Rgb::WHITE));
        assert_eq!(replay.point_visible(outside), Ok(reset));
        replay.set_clip_path(0, FillMode::Alternate, None).unwrap();
        assert_eq!(replay.pel_at(Point::default()), Ok(Rgb::WHITE));
        assert_eq!(replay.pel_at(outside), Ok(Rgb::BLACK));
        assert_eq!(replay.pel_at(reset_pel), Ok(if reset { Rgb::WHITE } else { Rgb::BLACK }));
    }
}

#[test]
fn metafile_output_replays_splines_and_widened_paths() {
    use dcpu32_gpi::device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::path::{FillMode, MPATH_STROKE};

    let origin = Point::new(2, 1);
    let draw = |ps: &mut Gpi<'_>| {
        ps.set_foreground(-2).unwrap();
        ps.poly_spline(&[Point::new(4, 4), Point::new(6, 4), Point::new(8, 1)]).unwrap();
        ps.set_line_width_geom(2).unwrap();
        ps.set_line_end(2).unwrap();
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(8, 6)).unwrap();
        ps.poly_spline(&[Point::new(10, 9), Point::new(12, 9), Point::new(14, 6)]).unwrap();
        ps.end_path().unwrap();
        ps.modify_path(1, MPATH_STROKE).unwrap();
        ps.set_line_width_geom(10).unwrap();
        ps.fill_path(1, FillMode::Winding).unwrap();
    };
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut expected = [0; 216];
    let mut direct = Gpi::new(&mut expected, 18, 12, &palette).unwrap();
    direct.set_position(origin).unwrap();
    draw(&mut direct);
    assert_eq!(direct.pel_at(Point::new(5, 3)), Ok(Rgb::WHITE));
    assert_eq!(direct.pel_at(Point::new(11, 8)), Ok(Rgb::WHITE));

    let mut storage = [0; 896];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(18, 12);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: None, size, colors: &[] }).unwrap();
    dc.create(size, GPIA_ASSOC | PU_PELS).unwrap().set_position(origin).unwrap();
    dc.open_metafile(&mut MetafileOpen { storage: Some(&mut storage), description: b"" }).unwrap();
    draw(dc.presentation().unwrap());
    dc.destroy(None).unwrap();
    dc.close().unwrap();
    let met = dc.close_metafile().unwrap();
    let mut actual = [0; 216];
    let mut replay = Gpi::new(&mut actual, 18, 12, &palette).unwrap();
    met.play(&mut replay, &mut [0; 252]).unwrap();
    assert_eq!(replay.pixels(), direct.pixels());
}

#[test]
fn metafile_spline_capacity_failure_keeps_the_contour_open() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};

    let mut storage = [0; 748];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(18, 12);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    let start = Point::new(2, 1);
    ps.begin_path(1).unwrap();
    ps.set_position(start).unwrap();
    assert_eq!(ps.poly_spline(&[Point::new(4, 4), Point::new(6, 4), Point::new(8, 1)]), Err(GpiError::CAPACITY));
    assert_eq!(ps.position(), start);
    ps.close_figure().unwrap();
    ps.end_path().unwrap();
    dc.destroy(None).unwrap();
    dc.close().unwrap();
    let met = dc.close_metafile().unwrap();
    let mut reader = met.first_graphics_data().unwrap();
    let mut order = [0; 16];
    assert_eq!(reader.read(&mut order), Ok(Some(16)));
    assert_eq!(&order[..2], &[0x70, 0x0e]);
    assert_eq!(reader.read(&mut order[..10]), Ok(Some(10)));
    assert_eq!(reader.read(&mut order[..10]), Ok(Some(10)));
    assert_eq!(reader.read(&mut [0; 56]), Ok(Some(56)));
    for (opcode, len) in [(0xd0, 8), (0x21, 10), (0x7d, 2), (0x7f, 2)] {
        assert_eq!(reader.read(&mut order), Ok(Some(len)));
        assert_eq!(order[0], opcode);
    }
    assert_eq!(reader.read(&mut order), Ok(None));
}

#[test]
fn metafile_play_options_validate_document_triplets_and_reject_open_segments() {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::SegmentStore;
    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0\x03\x18\x01\x06\x65demo");
    append_met_field(&mut bytes, 0xa9a8, &[]);
    let handle = Metafile::load(&mut bytes).unwrap();
    let mut pixels = [0; 1];
    let mut ps = Gpi::new(&mut pixels, 1, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut segments = SegmentStore::new();
    let mut desc = [0xff; 8];
    let mut count = -1;
    let mut request = PlayMetafile {
        printer: None, options: &[],
        renumbered_segments: Some(&mut count),
        description: &mut desc,
        scratch: &mut [],
    };
    segments.open(1).unwrap();
    assert!(handle.play_with_options(&mut ps, &mut segments, &mut request).is_err());
    assert_eq!(request.description, &[0xff; 8]);
    segments.close().unwrap();
    handle.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    assert_eq!(request.description, b"demo\0\xff\xff\xff");
    assert_eq!(request.renumbered_segments.as_deref(), Some(&0));

    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0\0\x65");
    append_met_field(&mut bytes, 0xa9a8, &[]);
    let malformed = Metafile::load(&mut bytes).unwrap();
    assert!(malformed.play_with_options(&mut ps, &mut segments, &mut request).is_err());
    assert_eq!(request.description, b"demo\0\xff\xff\xff");
    assert_eq!(ps.pixels(), &[0]);
}

#[test]
fn short_goca_color_survives_retention_conversion_and_metafile_playback() {
    use dcpu32_gpi::{metafile::{CoordinateFormat, Metafile}, segments::SegmentStore};

    let colors = [Rgb::BLACK, Rgb::new(0, 0, 255), Rgb::new(255, 0, 0)];
    let short = [0x0a, 2, 0x81, 4, 3, 0, 0, 0];
    let mut surface = [0; 5];
    let mut ps = Gpi::new(&mut surface, 5, 1, &colors).unwrap();
    let mut store = SegmentStore::new();
    let mut consumed = 0;
    store.open(1).unwrap();
    store.put_data(CoordinateFormat::PcShort, &short, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, short.len());
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[2, 2, 2, 2, 0]);

    let mut wide = [0; 12];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(CoordinateFormat::PcLong), &mut wide), Ok(12));
    assert_eq!(wide, [0x0a, 2, 0x81, 8, 3, 0, 0, 0, 0, 0, 0, 0]);

    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, &[]);
    append_met_field(&mut bytes, 0xa8bb, &[]);
    append_met_field(&mut bytes, 0xeebb, &wide);
    append_met_field(&mut bytes, 0xa9bb, &[]);
    append_met_field(&mut bytes, 0xa9a8, &[]);
    let met = Metafile::load(&mut bytes).unwrap();
    ps.erase();
    ps.set_position(Point::default()).unwrap();
    met.play(&mut ps, &mut [0; 16]).unwrap();
    assert_eq!(ps.pixels(), &[2, 2, 2, 2, 0]);
}

#[test]
fn color_setters_preserve_indices_until_drawing_or_segment_encoding() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort, segments::{DrawMode, SegmentStore}, GpiError,
    };

    let blue = Rgb::new(0, 0, 255);
    let mut surface = [0; 9];
    let system_blue = Rgb::new(0, 0, 127);
    let colors = [Rgb::BLACK, Rgb::WHITE, blue, system_blue];
    let mut ps = Gpi::new(&mut surface, 3, 3, &colors).unwrap();
    assert_eq!(ps.background(), -3);
    ps.set_foreground(-26).unwrap();
    assert_eq!(ps.foreground(), -26);
    assert_eq!(ps.set_foreground(-27), Err(GpiError::INVALID_COLOR));
    assert_eq!(ps.foreground(), -26);
    assert_eq!(ps.query_rgb_color(0, -26), Ok(system_blue));
    ps.set_pel_at(Point::default()).unwrap();
    assert_eq!(ps.pel_at(Point::default()), Ok(system_blue));
    ps.set_foreground(-6).unwrap();
    assert_eq!(ps.set_pel_at(Point::default()), Err(GpiError::INVALID_COLOR));

    ps.set_foreground(0xffffff).unwrap();
    assert_eq!(ps.foreground(), 0xffffff);
    assert_eq!(ps.set_foreground(0x1000000), Err(GpiError::INVALID_COLOR));
    ps.set_foreground(-2).unwrap();
    ps.set_background(767).unwrap();
    assert_eq!(ps.background(), 767);
    assert_eq!(ps.line(Point::new(2, 0)), Err(GpiError::INVALID_COLOR));
    ps.set_logical_color(0, blue).unwrap();
    ps.set_background(-3).unwrap();
    assert_eq!(ps.background(), -3);
    ps.set_back_mix(2);
    ps.image(0, 1, 1, &[0]).unwrap();
    assert_eq!(ps.pel_at(Point::default()), Ok(blue));

    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    store.set_color(&mut ps, 0x1000000, false).unwrap();
    store.set_color(&mut ps, 767, true).unwrap();
    assert_eq!(store.set_color(&mut ps, -6, false), Err(GpiError::INVALID_COLOR));
    store.close().unwrap();
    let mut bytes = [0; 12];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut bytes), Ok(12));
    assert_eq!(bytes, [0xa6, 4, 0, 0, 0, 0, 0xa7, 4, 0, 0xff, 2, 0]);
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!((ps.foreground(), ps.background()), (0, 767));
    assert_eq!(ps.set_pel_at(Point::default()), Err(GpiError::INVALID_COLOR));

    store.set_initial_segment_attr(dcpu32_gpi::segments::SegmentAttr::Dynamic, false);
    store.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
    store.open(2).unwrap();
    assert_eq!(store.set_color(&mut ps, 0x1000000, false), Err(GpiError::INVALID_COLOR));
    assert_eq!(store.set_color(&mut ps, -6, false), Err(GpiError::INVALID_COLOR));
    assert_eq!(store.element_pointer(), 0);
    store.set_color(&mut ps, 767, false).unwrap();
    assert_eq!(ps.foreground(), 767);
    store.close().unwrap();
}

#[test]
fn goca_color_orders_map_system_colors_and_restore_saved_foreground() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort, segments::SegmentStore, GpiError,
    };

    let mut surface = [0];
    let mut ps = Gpi::new(&mut surface, 1, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut store = SegmentStore::new();
    let mut consumed = 0;
    for (code, index) in [-3, 1, 2, 3, 4, 5, 6, 7, 0, -4, -5].into_iter().enumerate() {
        let short = [0x0a, code as u8];
        SegmentStore::new().put_data(PcShort, &short, &mut consumed, &mut ps).unwrap();
        assert_eq!(ps.foreground(), index);
        assert_eq!(consumed, 2);
    }

    store.put_data(PcShort, &[0x4a, 2], &mut consumed, &mut ps).unwrap();
    assert_eq!(ps.foreground(), 2);
    store.put_data(PcShort, &[0x3f, 0], &mut consumed, &mut ps).unwrap();
    assert_eq!(ps.foreground(), -5);
    store.put_data(PcShort, &[0x26, 2, 9, 0], &mut consumed, &mut ps).unwrap();
    assert_eq!(ps.foreground(), 9);
    store.put_data(PcShort, &[0x66, 2, 9, 0xff], &mut consumed, &mut ps).unwrap();
    assert_eq!(ps.foreground(), -4);
    let background = ps.background();
    store.put_data(PcShort, &[0x0b, 2, 0x4b, 8, 0x3f, 0], &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, 6);
    assert_eq!(ps.background(), background);
    assert_eq!(ps.foreground(), 9);
    store.put_data(PcShort, &[0x66, 2, 0xff, 2], &mut consumed, &mut ps).unwrap();
    assert_eq!(ps.foreground(), 767);
    assert_eq!(ps.line(Point::new(1, 0)), Err(GpiError::INVALID_COLOR));
    assert_eq!(ps.pixels(), &[0]);
    store.put_data(PcShort, &[0x3f, 0], &mut consumed, &mut ps).unwrap();
    assert_eq!(ps.foreground(), 9);

    store.put_data(PcShort, &[0x0a, 11, 0x4a, 2, 0x3f, 0], &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, 6);
    assert_eq!(ps.foreground(), 0xff0b);
    assert_eq!(ps.set_pel_at(Point::default()), Err(GpiError::INVALID_COLOR));
    assert_eq!(ps.marker(Point::default()), Err(GpiError::INVALID_COLOR));
    assert_eq!(ps.draw_box(Point::new(1, 1), BoxStyle::Fill), Err(GpiError::INVALID_COLOR));
    assert_eq!(ps.pixels(), &[0]);
    ps.set_foreground(-2).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    assert_eq!(ps.pixels(), &[1]);
}

#[test]
fn goca_background_is_checked_at_rasterization_and_survives_pop() {
    use dcpu32_gpi::{
        bitmap::Compression, metafile::CoordinateFormat::PcShort, segments::SegmentStore, GpiError,
    };

    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &colors).unwrap();
    let mut store = SegmentStore::new();
    let mut consumed = 0;
    ps.set_foreground(-2).unwrap();
    store.put_data(PcShort, &[0xe7, 4, 0, 0xff, 2, 0], &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, 6);
    assert_eq!(ps.background(), 767);
    assert_eq!(ps.line(Point::new(2, 0)), Err(GpiError::INVALID_COLOR));
    assert_eq!(ps.set_pel_at(Point::default()), Err(GpiError::INVALID_COLOR));
    assert_eq!(ps.image(0, 1, 1, &[0x80]), Err(GpiError::INVALID_COLOR));
    assert_eq!(ps.pixels(), &[0; 9]);

    let mut target = [0; 9];
    let mut dst = Gpi::new(&mut target, 3, 3, &colors).unwrap();
    let copy = [Point::default(), Point::new(2, 2), Point::default()];
    assert_eq!(
        dst.bit_blt(Some(&ps), &copy, 0xcc, Compression::Ignore),
        Err(GpiError::INVALID_COLOR),
    );
    store.put_data(PcShort, &[0x3f, 0], &mut consumed, &mut ps).unwrap();
    assert_eq!(ps.background(), -3);
    ps.line(Point::new(2, 0)).unwrap();
    assert_eq!(ps.pel_at(Point::new(1, 0)), Ok(Rgb::WHITE));

    let orders = [0xa7, 4, 0, 0xff, 2, 0, 0xe7, 4, 0, 0, 0, 0, 0x3f, 0];
    store.put_data(PcShort, &orders, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, orders.len());
    assert_eq!(ps.background(), 767);
}

#[test]
fn metafile_rerecording_preserves_deferred_color_indices() {
    use dcpu32_gpi::{
        device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS},
        metafile::CoordinateFormat::PcShort,
        segments::SegmentStore,
    };

    let mut storage = [0; 1024];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(4, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    let orders = [
        0x0a, 9, 0x66, 2, 0xff, 2, 0xe7, 4, 0, 0xff, 2, 0, 0x3f, 0, 0x3f, 0,
        0x81, 4, 3, 0, 0, 0,
    ];
    let mut consumed = 0;
    SegmentStore::new().put_data(PcShort, &orders, &mut consumed, ps).unwrap();
    assert_eq!(consumed, orders.len());
    dc.destroy(None).unwrap();
    dc.close().unwrap();
    let met = dc.close_metafile().unwrap();
    assert!(met.bytes().windows(6).any(|bytes| bytes == [0xe6, 4, 0, 0xff, 2, 0]));
    assert!(met.bytes().windows(6).any(|bytes| bytes == [0xe7, 4, 0, 0xff, 2, 0]));
    let mut surface = [0; 4];
    let mut ps = Gpi::new(&mut surface, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    met.play(&mut ps, &mut [0; 256]).unwrap();
    assert_eq!(ps.foreground(), -4);
    assert_eq!(ps.background(), -3);
    assert_eq!(ps.pel_at(Point::new(2, 0)), Ok(Rgb::WHITE));
}

#[test]
fn metafile_records_logical_color_changes_at_the_point_of_use() {
    use dcpu32_gpi::color::{ColorFormat, RESET};
    use dcpu32_gpi::device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::metafile::PlayMetafile;
    use dcpu32_gpi::segments::SegmentStore;

    let mut storage = [0; 1408];
    let mut short = [0; 250];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(3, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: None, size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.set_cp(437).unwrap();
    ps.create_log_color_table(RESET, ColorFormat::Indexed, 0, &[42, 0xff0000]).unwrap();
    let mut request = MetafileOpen { storage: Some(&mut short), description: b"" };
    assert_eq!(dc.open_metafile(&mut request), Err(GpiError::CAPACITY));
    assert!(request.storage.is_some());
    dc.open_metafile(&mut MetafileOpen { storage: Some(&mut storage), description: b"" }).unwrap();
    let ps = dc.presentation().unwrap();
    ps.set_foreground(42).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    ps.create_log_color_table(0, ColorFormat::Consecutive, 42, &[0x00ff00]).unwrap();
    ps.set_pel_at(Point::new(1, 0)).unwrap();
    dc.set_metafile_recording(false).unwrap();
    dc.presentation().unwrap().create_log_color_table(RESET, ColorFormat::Indexed, 0, &[42, 0x0000ff]).unwrap();
    dc.presentation().unwrap().set_cp(500).unwrap();
    dc.set_metafile_recording(true).unwrap();
    dc.presentation().unwrap().set_pel_at(Point::new(2, 0)).unwrap();
    let mut metafile = dc.close_metafile().unwrap();
    assert_eq!(metafile.query_code_page(), Ok(437));
    let mcf = [0, 83, 0xd3, 0xab, 0x8a, 0, 0, 0, 0, 75, 12, 2, 0x84, 0];
    let mcf_start = metafile.bytes().windows(mcf.len()).position(|field| field == mcf).unwrap();
    assert_eq!(&metafile.bytes()[mcf_start - 36..mcf_start - 33], &[0xd3, 0xa8, 0xc7]);
    assert_eq!(&metafile.bytes()[mcf_start + 101..mcf_start + 104], &[0xd3, 0xa6, 0xbb]);
    let mut table = [-1; 36];
    let (format, written) = metafile.query_logical_color_table(&mut table).unwrap();
    assert!(format == ColorFormat::Indexed);
    assert_eq!(written, 34);
    assert_eq!(&table[32..], &[42, 0xff0000, -1, -1]);
    let cat = [1, 10, 0xd3, 0xb0, 0x77, 0, 0, 0, 0x40, 0, 0];
    assert!(metafile.bytes().windows(cat.len()).any(|field| field == cat));

    let palette = [Rgb::BLACK, Rgb::WHITE, Rgb::from_u32(0xff0000), Rgb::from_u32(0x00ff00), Rgb::from_u32(0x0000ff)];
    let mut pixels = [0; 3];
    let mut replay = Gpi::new(&mut pixels, 3, 1, &palette).unwrap();
    replay.create_log_color_table(RESET, ColorFormat::Indexed, 0, &[42, 0xffffff]).unwrap();
    let mut scratch = [0; 1024];
    metafile.play(&mut replay, &mut scratch).unwrap();
    assert_eq!(replay.pixels(), &[1, 1, 1]);

    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 3, 0, 0, 3], renumbered_segments: None, description: &mut [], scratch: &mut scratch,
    };
    let mut segments = SegmentStore::new();
    replay.erase();
    metafile.play_with_options(&mut replay, &mut segments, &mut request).unwrap();
    assert_eq!(replay.pixels(), &[2, 3, 4]);
    assert_eq!(replay.logical_color(42).rgb, palette[4]);
    assert_eq!(replay.query_cp(), 500);

    let command = [0xfe, 0xd5, 0, 22, 1, 0];
    let offset = metafile.bytes().windows(command.len()).position(|bytes| bytes == command).unwrap();
    metafile.set_bits(offset + 18, &[2]).unwrap();
    replay.erase();
    assert_eq!(metafile.play_with_options(&mut replay, &mut segments, &mut request), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(replay.pixels(), &[0; 3]);
}

#[test]
fn metafile_records_direct_rgb_catalog() {
    use dcpu32_gpi::color::ColorFormat;
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};
    let mut storage = [0; 576];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(1, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.create_log_color_table(0, ColorFormat::Rgb, 0, &[]).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    let metafile = dc.close_metafile().unwrap();
    let (format, written) = metafile.query_logical_color_table(&mut []).unwrap();
    assert!(format == ColorFormat::Rgb);
    assert_eq!(written, 0);
    let cat = [0, 21, 0xd3, 0xb0, 0x77, 0, 0, 0, 0x40, 0, 0, 10, 2, 0, 1, 255, 255, 255, 8, 8, 8];
    assert!(metafile.bytes().windows(cat.len()).any(|field| field == cat));
}

#[test]
fn metafile_play_can_replace_the_logical_color_table() {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::SegmentStore;
    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
    let bitmap_name = b"01000000";
    append_met_field(&mut bytes, 0xa8fb, bitmap_name);
    append_met_field(&mut bytes, 0xa8c6, bitmap_name);
    append_met_field(&mut bytes, 0xa877, bitmap_name);
    append_met_field(&mut bytes, 0xb077, &[0, 0, 1, 17, 1, 0, 1, 0, 0, 0, 8, 8, 8, 3, 0, 0, 0, 255, 255, 255]);
    append_met_field(&mut bytes, 0xa977, bitmap_name);
    append_met_field(&mut bytes, 0xa9c6, bitmap_name);
    append_met_field(&mut bytes, 0xa6fb, &[1, 0, 0, 0, 0, 0, 1, 0, 1]);
    append_met_field(&mut bytes, 0xeefb, &[
        0x91, 1, 0xff, 0x94, 9, 2, 0, 0, 0, 0, 0, 1, 0, 1,
        0x95, 2, 3, 3, 0x96, 1, 1, 0x98, 2, 1, 1, 0x97, 1, 1,
    ]);
    append_met_field(&mut bytes, 0xeefb, &[0xfe, 0x92, 0, 4, 0x80, 0, 0, 0, 0x93, 0]);
    let bitmap_end = bytes.len() + 8;
    append_met_field(&mut bytes, 0xa9fb, bitmap_name);
    append_met_field(&mut bytes, 0xa877, b"00000004");
    let cat = bytes.len() + 8;
    append_met_field(&mut bytes, 0xb077, &[
        0, 0, 0,
        15, 1, 0, 1, 0, 0, 30, 8, 8, 8, 4, 0, 255, 255, 255,
        15, 1, 0, 1, 0, 0, 32, 8, 8, 8, 4, 0, 0, 0, 0,
    ]);
    append_met_field(&mut bytes, 0xa977, b"00000004");
    append_met_field(&mut bytes, 0xa8bb, b"00000002");
    append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4]);
    append_met_field(&mut bytes, 0xeebb, &[0xa6, 4, 0, 30, 0, 0, 0xc1, 8, 1, 0, 0, 0, 3, 0, 0, 0]);
    append_met_field(&mut bytes, 0xa9bb, b"00000002");
    append_met_field(&mut bytes, 0xa9a8, b"00000001");
    let mut metafile = Metafile::load(&mut bytes).unwrap();
    let mut entries = [0; 4];
    assert_eq!(metafile.query_logical_color_table(&mut entries).unwrap().1, 4);
    assert_eq!(entries, [30, 0xffffff, 32, 0]);
    let mut pixels = [0; 4];
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut registers = colors;
    let mut ps = Gpi::new_with_programmable_palette(&mut pixels, 4, 1, &colors, &mut registers).unwrap();
    ps.set_logical_color(30, Rgb::BLACK).unwrap();
    ps.set_logical_color(50, Rgb::WHITE).unwrap();
    let mut segments = SegmentStore::new();
    let mut request = PlayMetafile {
        printer: None, options: &[],
        renumbered_segments: None,
        description: &mut [],
        scratch: &mut [0; 32],
    };
    metafile.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 0, 0]);
    assert_eq!(ps.logical_color(50).rgb, Rgb::WHITE);

    request.options = &[0, 0, 0, 0, 0, 2, 3];
    metafile.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    assert_eq!(ps.logical_color(30).rgb, Rgb::BLACK);
    request.options = &[0, 0, 0, 0, 0, 0, 3, 2];
    metafile.set_bits(bitmap_end, b"2").unwrap();
    assert!(metafile.play_with_options(&mut ps, &mut segments, &mut request).is_err());
    assert_eq!(ps.pixels(), &[0, 0, 0, 0]);
    metafile.set_bits(bitmap_end, b"0").unwrap();
    metafile.set_bits(cat + 3 + 15 + 11, &[1]).unwrap();
    assert!(metafile.play_with_options(&mut ps, &mut segments, &mut request).is_err());
    assert_eq!(ps.logical_color(30).rgb, Rgb::BLACK);
    assert_eq!(ps.pixels(), &[0, 0, 0, 0]);

    metafile.set_bits(cat + 3 + 15 + 11, &[0]).unwrap();
    metafile.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 1, 1]);
    assert_eq!(ps.logical_color(30).rgb, Rgb::WHITE);
    let mut color = [0; 1];
    assert_eq!(ps.query_log_color_table(0, 50, &mut color).unwrap(), 0);
    assert!(ps.realize_color_table().is_err());
    request.options = &[0, 0, 0, 0, 0, 0, 3];
    metafile.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    ps.realize_color_table().unwrap();
}

#[test]
fn metafile_graphics_descriptor_sets_display_control() {
    use dcpu32_gpi::metafile::Metafile;
    use dcpu32_gpi::segments::SegmentStore;
    use dcpu32_gpi::DCTL_DISPLAY;

    for (display_word, enabled) in [(0u8, 1), (0x40, 0)] {
        let mut bytes = Vec::new();
        append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
        append_met_field(&mut bytes, 0xa8bb, b"00000002");
        append_met_field(&mut bytes, 0xa6bb, &[
            0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4,
            0x21, 6, 0x0f, 0x80, 0, 0x8f, display_word, 0,
        ]);
        append_met_field(&mut bytes, 0xeebb, &[
            0x70, 0x0e, 0, 0, 0, 0, 0x70, 0, 0, 14, 0, 0, 0, 0, 0, 0,
            0x21, 4, 1, 0, 0, 0,
            0x3e, 0,
            0x81, 4, 3, 0, 0, 0,
        ]);
        append_met_field(&mut bytes, 0xa9bb, b"00000002");
        append_met_field(&mut bytes, 0xa9a8, b"00000001");
        let metafile = Metafile::load(&mut bytes).unwrap();
        let mut pixels = [0; 5];
        let mut ps = Gpi::new(&mut pixels, 5, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        ps.set_foreground(-2).unwrap();
        ps.set_draw_control(&SegmentStore::new(), DCTL_DISPLAY, 1 - enabled).unwrap();
        metafile.play(&mut ps, &mut [0; 30]).unwrap();
        assert_eq!(ps.pixels(), &[0, enabled as u8, enabled as u8, enabled as u8, 0]);
        assert_eq!(ps.position(), Point::new(3, 0));
        assert_eq!(ps.query_draw_control(DCTL_DISPLAY), Ok(enabled));
    }
}

#[test]
fn metafile_skips_unknown_fields_and_defaults_without_joining_interrupted_data() {
    use dcpu32_gpi::metafile::Metafile;

    let data = [
        0x70, 0x0e, 0, 0, 0, 0, 0x70, 0, 0, 24, 0, 0, 0, 0, 0, 0,
        0xa6, 4, 0, 2, 0, 0,
        0x21, 4, 10, 0, 49, 0,
        0x3e, 0,
        0xfe, 0xff, 0, 0,
        0x81, 4, 30, 0, 49, 0,
    ];
    let descriptor = [
        0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 9,
        0x21, 7, 8, 0xe0, 0, 0x8f, 0, 5, 4,
        0x21, 4, 0x7f, 0, 0, 0x8f,
        0x21, 0,
        0xf5, 2, 0x12, 0x34,
    ];
    let red = Rgb::new(255, 0, 0);
    let colors = [Rgb::BLACK, Rgb::WHITE, red];
    for (split, separator, valid, end, pel) in [
        (25, None, true, Point::new(30, 49), red),
        (0, Some(0xfafa), true, Point::default(), Rgb::BLACK),
        (8, Some(0xfafa), false, Point::default(), Rgb::BLACK),
        (16, Some(0xfafa), true, Point::default(), Rgb::BLACK),
        (25, Some(0xeeee), true, Point::default(), Rgb::BLACK),
        (25, Some(0xab77), true, Point::default(), Rgb::BLACK),
        (28, Some(0xfafa), true, Point::new(10, 49), Rgb::BLACK),
        (39, Some(0xfafa), true, Point::new(10, 49), Rgb::BLACK),
        (40, Some(0xfafa), true, Point::new(30, 49), red),
    ] {
        let mut bytes = Vec::new();
        append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
        append_met_field(&mut bytes, 0xfafa, b"opaque");
        append_met_field(&mut bytes, 0xa8bb, b"00000002");
        append_met_field(&mut bytes, 0xa6bb, &descriptor);
        append_met_field(&mut bytes, 0xeebb, &data[..split]);
        if let Some(kind) = separator {
            append_met_field(&mut bytes, kind, b"ignored");
        }
        if split != data.len() {
            append_met_field(&mut bytes, 0xeebb, &data[split..]);
        }
        append_met_field(&mut bytes, 0xa9bb, b"00000002");
        append_met_field(&mut bytes, 0xa9a8, b"00000001");
        let metafile = Metafile::load(&mut bytes).unwrap();
        let mut pixels = [0; 64 * 64];
        let mut ps = Gpi::new(&mut pixels, 64, 64, &colors).unwrap();
        ps.set_logical_color(2, red).unwrap();
        assert_eq!(metafile.play(&mut ps, &mut [0; 64]).is_ok(), valid, "split {split}");
        assert_eq!(ps.pel_at(Point::new(18, 49)), Ok(pel), "split {split}");
        assert_eq!(ps.position(), end, "split {split}");
    }
}

#[test]
fn metafile_play_respects_segment_visibility_and_chaining() {
    use dcpu32_gpi::metafile::Metafile;
    use dcpu32_gpi::segments::SegmentStore;
    use dcpu32_gpi::{DCTL_BOUNDARY, DCTL_DISPLAY};

    let first_line = [0x21, 4, 1, 0, 0, 0, 0x81, 4, 3, 0, 0, 0];
    let second_line = [0x21, 4, 1, 0, 1, 0, 0x81, 4, 3, 0, 1, 0];
    let mut hidden_line = vec![0xfe, 0xd5, 0, 6, 6, 0, 0, 0, 0, 0];
    hidden_line.extend(first_line);
    let empty = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for (flags, orders, append_visible, end, bounds) in [
        ([0xd1, 0], first_line.as_slice(), false, Point::new(3, 0), Rect::new(1, 0, 3, 0)),
        ([0x51, 0x80], first_line.as_slice(), false, Point::default(), empty),
        ([0xd1, 0], hidden_line.as_slice(), true, Point::new(3, 1), Rect::new(1, 0, 3, 1)),
        ([0x51, 0x80], &[0xfe, 0xff, 0xff, 0xff], true, Point::new(3, 1), Rect::new(1, 1, 3, 1)),
    ] {
        let mut data = Vec::new();
        let mut segment = |id, flags: [u8; 2], orders: &[u8]| {
            data.extend([
                0x70, 0x0e, 0, 0, 0, id, flags[0], flags[1],
                0, orders.len() as u8, 0, 0, 0, 0, 0, 0,
            ]);
            data.extend_from_slice(orders);
        };
        segment(1, flags, orders);
        if append_visible {
            segment(2, [0x51, 0], &second_line);
        }

        let mut bytes = Vec::new();
        append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
        append_met_field(&mut bytes, 0xa8bb, b"00000002");
        append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4]);
        append_met_field(&mut bytes, 0xeebb, &data[..13]);
        append_met_field(&mut bytes, 0xeebb, &data[13..]);
        append_met_field(&mut bytes, 0xa9bb, b"00000002");
        append_met_field(&mut bytes, 0xa9a8, b"00000001");
        let metafile = Metafile::load(&mut bytes).unwrap();
        let mut pixels = [0; 10];
        let mut ps = Gpi::new(&mut pixels, 5, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        ps.set_foreground(-2).unwrap();
        ps.set_draw_control(&SegmentStore::new(), DCTL_BOUNDARY, 1).unwrap();
        metafile.play(&mut ps, &mut vec![0; data.len()]).unwrap();
        assert_eq!(ps.pel_at(Point::new(2, 0)), Ok(Rgb::BLACK));
        let next_color = if append_visible { Rgb::WHITE } else { Rgb::BLACK };
        assert_eq!(ps.pel_at(Point::new(2, 1)), Ok(next_color));
        assert_eq!(ps.position(), end);
        assert_eq!(ps.query_boundary_data(), Ok(bounds));
        assert_eq!(ps.query_draw_control(DCTL_DISPLAY), Ok(1));
    }
}

#[test]
fn metafile_segment_clip_reset_follows_chaining_and_fastchain_flags() {
    use dcpu32_gpi::metafile::Metafile;
    use dcpu32_gpi::path::{ClipPath, FillMode};

    let file_inside = Point::new(5, 4);
    let caller_inside = Point::new(2, 1);
    let commands = [
        0xd0, 6, 0, 0, 1, 0, 0, 0,
        0x21, 4, 4, 0, 3, 0,
        0x81, 4, 8, 0, 3, 0,
        0x81, 4, 8, 0, 6, 0,
        0x81, 4, 4, 0, 6, 0,
        0x7f, 0,
        0xb4, 6, 4, 0, 1, 0, 0, 0,
    ];
    for (first, next, split_clip, inside, outside) in [
        (0, None, false, true, false),
        (1, None, false, false, false),
        (0x80, None, false, false, false),
        (0, Some([0, 0]), false, true, true),
        (0, Some([0x80, 0]), false, true, true),
        (0, Some([0, 0x80]), false, true, false),
        (0, Some([1, 0]), false, true, false),
        (0, Some([0x81, 0]), true, false, false),
        (0x80, Some([1, 0]), true, true, false),
    ] {
        let boundary = commands.len() - if split_clip { 8 } else { 0 };
        let mut data = vec![0x70, 0x0e, 0, 0, 0, 0, first, 0, 0, boundary as u8, 0, 0, 0, 0, 0, 0];
        data.extend_from_slice(&commands[..boundary]);
        if let Some([attrs, chaining]) = next {
            let length = commands.len() - boundary;
            data.extend([0x70, 0x0e, 0, 0, 0, 2, attrs, chaining, 0, length as u8, 0, 0, 0, 0, 0, 0]);
            data.extend_from_slice(&commands[boundary..]);
        }
        let mut bytes = Vec::new();
        append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
        append_met_field(&mut bytes, 0xa8bb, b"00000002");
        append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4]);
        append_met_field(&mut bytes, 0xeebb, &data);
        append_met_field(&mut bytes, 0xa9bb, b"00000002");
        append_met_field(&mut bytes, 0xa9a8, b"00000001");
        let met = Metafile::load(&mut bytes).unwrap();
        let mut pixels = [0; 120];
        let mut file_clips = [ClipPath::default()];
        let mut caller_clip = ClipPath::default();
        let mut ps = Gpi::new(&mut pixels, 12, 10, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(1, 1)).unwrap();
        ps.line(Point::new(2, 1)).unwrap();
        ps.line(Point::new(2, 2)).unwrap();
        ps.line(Point::new(1, 2)).unwrap();
        ps.end_path().unwrap();
        ps.set_clip_path(1, FillMode::Alternate, Some(&mut caller_clip)).unwrap();
        assert_eq!(ps.point_visible(caller_inside), Ok(true));
        assert_eq!(ps.point_visible(file_inside), Ok(false));
        ps.provide_metafile_clip_storage(&mut file_clips);
        met.play(&mut ps, &mut [0; 96]).unwrap();
        assert_eq!(ps.point_visible(file_inside), Ok(inside), "{first}, {next:?}");
        assert_eq!(ps.point_visible(caller_inside), Ok(outside), "{first}, {next:?}");
    }
}

#[test]
fn metafile_segment_boundary_resets_primitive_attributes_unless_fastchain() {
    use dcpu32_gpi::metafile::Metafile;
    use dcpu32_gpi::transform::MatrixMode;
    use dcpu32_gpi::{AM_PRESERVE, LineStyle};

    let first = [0x70, 0x0e, 0, 0, 0, 0, 1, 0, 0, 20, 0, 0, 0, 0, 0, 0];
    let orders = [0xa6, 4, 0x40, 2, 0, 0, 0x18, 2, 0x21, 4, 1, 0, 4, 0, 0x81, 4, 6, 0, 4, 0];
    for (flags, chaining, resets) in [(0, 0, true), (0x80, 0, true), (1, 0, false), (0, 0x80, false)] {
        let next = [0x70, 0x0e, 0, 0, 0, 2, flags, chaining, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut bytes = Vec::new();
        append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
        append_met_field(&mut bytes, 0xa8bb, b"00000002");
        append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4]);
        append_met_field(&mut bytes, 0xeebb, &[first.as_slice(), &orders, &next].concat());
        append_met_field(&mut bytes, 0xa9bb, b"00000002");
        append_met_field(&mut bytes, 0xa9a8, b"00000001");
        let met = Metafile::load(&mut bytes).unwrap();
        let mut pixels = [0; 120];
        let mut ps = Gpi::new(&mut pixels, 12, 10, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let attributes = |ps: &Gpi<'_>| [
            ps.foreground(), ps.background(), i32::from(ps.line_style().os2_code().unwrap()),
            ps.line_width(), ps.line_width_geom(), ps.line_end(), ps.line_join(),
            i32::from(ps.pattern()), i32::from(ps.query_marker()), ps.char_mode(),
        ];
        let default_attrs = attributes(&ps);
        let default_box = ps.char_box().unwrap();
        let default_angle = ps.char_angle();
        let default_model = ps.model_transform();
        ps.set_background(3).unwrap();
        ps.set_mix(MixMode::Xor).unwrap();
        ps.set_back_mix(2);
        ps.set_line_style(LineStyle::ShortDash).unwrap();
        ps.set_line_width(2 << 16).unwrap();
        ps.set_line_width_geom(5).unwrap();
        ps.set_line_end(2).unwrap();
        ps.set_line_join(3).unwrap();
        ps.set_pattern(5).unwrap();
        ps.set_marker(5).unwrap();
        ps.set_pattern_ref_point(Point::new(3, 4)).unwrap();
        ps.set_char_mode(2).unwrap();
        ps.set_char_angle(Point::new(0, 1)).unwrap();
        ps.set_char_box(25 << 16, 18 << 16).unwrap();
        ps.set_model_transform(&[65536, 0, 0, 0, 65536, 0, 3, 7], MatrixMode::Replace).unwrap();
        ps.set_attr_mode(AM_PRESERVE).unwrap();
        let page = ps.query_cp();
        let model = ps.model_transform();
        let mut inherited_attrs = attributes(&ps);
        inherited_attrs[0] = -2;

        met.play(&mut ps, &mut [0; 96]).unwrap();
        assert_eq!(attributes(&ps), if resets { default_attrs } else { inherited_attrs });
        assert_eq!(ps.mix(), if resets { MixMode::Overwrite } else { MixMode::Xor });
        assert_eq!(ps.back_mix(), if resets { MixMode::Leave } else { MixMode::Overwrite });
        assert_eq!(ps.position(), if resets { Point::default() } else { Point::new(6, 4) });
        assert_eq!(ps.pattern_ref_point(), if resets { Point::default() } else { Point::new(3, 4) });
        assert_eq!(ps.char_angle(), if resets { default_angle } else { Point::new(0, 1) });
        assert_eq!(ps.char_box(), Ok(if resets { default_box } else { Point::new(25 << 16, 18 << 16) }));
        assert_eq!(ps.model_transform(), if resets { default_model } else { model });
        assert_eq!(ps.attr_mode(), AM_PRESERVE);
        assert_eq!(ps.query_cp(), page);
    }
}

#[test]
fn metafile_preflight_uses_segment_origin_for_relative_lines() {
    use dcpu32_gpi::metafile::Metafile;

    for (flags, resets) in [(0, true), (1, false)] {
        let data = [
            0x70, 0x0e, 0, 0, 0, 0, flags, 0, 0, 4, 0, 0, 0, 0, 0, 0,
            0xa1, 2, 1, 0,
        ];
        let mut bytes = Vec::new();
        append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
        append_met_field(&mut bytes, 0xa8bb, b"00000002");
        append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4]);
        append_met_field(&mut bytes, 0xeebb, &data);
        append_met_field(&mut bytes, 0xa9bb, b"00000002");
        append_met_field(&mut bytes, 0xa9a8, b"00000001");
        let mut pixels = [0; 3];
        let mut ps = Gpi::new(&mut pixels, 3, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let caller_position = Point::new(i32::MAX, 0);
        ps.set_position(caller_position).unwrap();
        let result = Metafile::load(&mut bytes).unwrap().play(&mut ps, &mut [0; 24]);
        if resets {
            assert_eq!(result, Ok(()));
            assert_eq!(ps.position(), Point::new(1, 0));
            assert_eq!(ps.pixels(), &[1, 1, 0]);
        } else {
            assert_eq!(result, Err(GpiError::INVALID_PARAMETER));
            assert_eq!(ps.position(), caller_position);
            assert_eq!(ps.pixels(), &[0, 0, 0]);
        }
    }
}

#[test]
fn metafile_retained_segment_resets_attributes_on_separate_draw() {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::{DrawMode, SegmentStore};
    use dcpu32_gpi::transform::MatrixMode;
    use dcpu32_gpi::LineStyle;

    for (flags, chaining, resets) in [(0, 0, true), (1, 0, false), (0, 0x80, true), (1, 0x80, false)] {
        let data = [0x70, 0x0e, 0, 0, 0, 7, flags, chaining, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut bytes = Vec::new();
        append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
        append_met_field(&mut bytes, 0xa8bb, b"00000002");
        append_met_field(&mut bytes, 0xeebb, &data);
        append_met_field(&mut bytes, 0xa9bb, b"00000002");
        append_met_field(&mut bytes, 0xa9a8, b"00000001");
        let mut backing = [0; 16];
        let mut segments = SegmentStore::new();
        segments.provide_metafile_storage(&mut backing);
        segments.set_draw_mode(DrawMode::Retain).unwrap();
        let mut pixels = [0; 3];
        let mut ps = Gpi::new(&mut pixels, 3, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut request = PlayMetafile {
            printer: None, options: &[], renumbered_segments: None, description: &mut [], scratch: &mut [0; 24],
        };
        Metafile::load(&mut bytes).unwrap().play_with_options(&mut ps, &mut segments, &mut request).unwrap();
        bytes.fill(0);
        let identity = ps.model_transform();
        ps.set_foreground(6).unwrap();
        ps.set_line_style(LineStyle::DashDot).unwrap();
        ps.set_position(Point::new(3, 4)).unwrap();
        ps.set_model_transform(&[65536, 0, 0, 0, 65536, 0, 3, 7], MatrixMode::Replace).unwrap();
        let model = ps.model_transform();

        segments.draw_segment(7, &mut ps).unwrap();
        assert_eq!(ps.foreground(), if resets { -3 } else { 6 });
        assert_eq!(ps.line_style(), if resets { LineStyle::Solid } else { LineStyle::DashDot });
        assert_eq!(ps.position(), if resets { Point::default() } else { Point::new(3, 4) });
        assert_eq!(ps.model_transform(), if resets { identity } else { model });
    }
}

#[test]
fn metafile_retains_named_segments_in_the_requested_mode() {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::{DrawMode, SegmentStore};

    for mode in [DrawMode::Draw, DrawMode::Retain, DrawMode::DrawAndRetain] {
        let mut bytes = named_line_metafile(&[7]);
        let mut backing = [0; 20];
        let mut segments = SegmentStore::new();
        segments.provide_metafile_storage(&mut backing);
        segments.set_draw_mode(mode).unwrap();
        let mut pixels = [0; 5];
        let mut ps = Gpi::new(&mut pixels, 5, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut request = PlayMetafile {
            printer: None, options: &[],
            renumbered_segments: None,
            description: &mut [],
            scratch: &mut [0; 96],
        };
        Metafile::load(&mut bytes).unwrap().play_with_options(&mut ps, &mut segments, &mut request).unwrap();
        bytes.fill(0);
        let drawn = if mode.draws() { Rgb::WHITE } else { Rgb::BLACK };
        let end = if mode.draws() { Point::new(3, 0) } else { Point::default() };
        assert_eq!(ps.pel_at(Point::new(2, 0)), Ok(drawn));
        assert_eq!(ps.position(), end);
        assert_eq!(segments.segment_names(1, 16).next(), mode.retains().then_some(7));
        if mode.retains() {
            ps.erase();
            segments.draw_segment(7, &mut ps).unwrap();
            assert_eq!(ps.pel_at(Point::new(2, 0)), Ok(Rgb::WHITE));
        }
    }
}

#[test]
fn metafile_retains_complete_commands_from_an_interrupted_segment() {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::{DrawMode, SegmentStore};

    let orders = [
        0xa6, 4, 0, 2, 0, 0,
        0x21, 4, 1, 0, 0, 0,
        0x3e, 0,
        0xfe, 0xff, 0, 0,
        0x81, 4, 3, 0, 0, 0,
    ];
    let canonical = [&orders[..12], &orders[14..]].concat();
    for mode in [DrawMode::Retain, DrawMode::DrawAndRetain] {
        for chained in [false, true] {
            for (cut, length) in [(0, 0), (3, 0), (9, 6), (13, 12), (17, 12), (23, 16), (24, 22)] {
                let mut data = vec![0x70, 0x0e, 0, 0, 0, 1, 0x51, 0, 0, 24, 0, 0, 0, 0, 0, 0];
                if !chained {
                    data[7] = 0x80;
                }
                data.extend_from_slice(&orders[..cut]);
                let mut bytes = Vec::new();
                append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
                append_met_field(&mut bytes, 0xa8bb, b"00000002");
                append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4]);
                append_met_field(&mut bytes, 0xeebb, &data);
                append_met_field(&mut bytes, 0xfafa, b"gap");
                append_met_field(&mut bytes, 0xeebb, &orders[cut..]);
                append_met_field(&mut bytes, 0xa9bb, b"00000002");
                append_met_field(&mut bytes, 0xa9a8, b"00000001");

                let mut backing = vec![0; length];
                let mut segments = SegmentStore::new();
                segments.provide_metafile_storage(&mut backing);
                segments.set_draw_mode(mode).unwrap();
                let mut pixels = [0; 5];
                let mut ps = Gpi::new(&mut pixels, 5, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
                ps.set_logical_color(2, Rgb::WHITE).unwrap();
                let mut request = PlayMetafile {
                    printer: None, options: &[], renumbered_segments: None,
                    description: &mut [], scratch: &mut [0; 96],
                };
                Metafile::load(&mut bytes).unwrap().play_with_options(&mut ps, &mut segments, &mut request).unwrap();
                bytes.fill(0);

                assert_eq!(segments.segment_names(1, 16).collect::<Vec<_>>(), [1]);
                assert_eq!(segments.native_segment_length(1), Ok(length as i32));
                let mut exported = [0; 32];
                let written = segments.get_data(1, &mut 0, &mut None, &mut exported).unwrap();
                assert_eq!(&exported[..written], &canonical[..length]);
                let fills = cut == orders.len();
                let drawn = if fills && mode.draws() && chained { Rgb::WHITE } else { Rgb::BLACK };
                assert_eq!(ps.pel_at(Point::new(2, 0)), Ok(drawn));
                ps.erase();
                segments.draw_segment(1, &mut ps).unwrap();
                assert_eq!(ps.pel_at(Point::new(2, 0)), Ok(if fills { Rgb::WHITE } else { Rgb::BLACK }));
            }
        }
    }
}

#[test]
fn named_metafile_segment_retains_and_replays_clip_orders() {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::path::{ClipPath, FillMode};
    use dcpu32_gpi::segments::{DrawMode, SegmentStore};

    let file_inside = Point::new(5, 4);
    let caller_inside = Point::new(2, 1);
    let clip = [
        0xfe, 0xd5, 0, 6, 6, 0, 1, 0, 0, 0,
        0xd5, 10, 0x80, 1, 0, 0, 0, 0, 0, 0, 0, 0,
        0xd0, 6, 0, 0, 1, 0, 0, 0,
        0x21, 4, 4, 0, 3, 0,
        0x81, 4, 8, 0, 3, 0,
        0x81, 4, 8, 0, 6, 0,
        0x81, 4, 4, 0, 6, 0,
        0x7f, 0,
        0xb4, 6, 4, 0, 1, 0, 0, 0,
        0x21, 4, 0, 0, 4, 0,
        0x81, 4, 10, 0, 4, 0,
    ];
    for (flags, reset, inside, outside) in [
        ([0, 0], false, true, false),
        ([0, 0x80], false, true, false),
        ([1, 0], false, false, false),
        ([0x80, 0], false, false, false),
        ([0, 0], true, true, true),
    ] {
        let reset_order = [0xb4, 6, 0, 0, 0, 0, 0, 0];
        let length = clip.len() + if reset { reset_order.len() } else { 0 };
        let mut data = vec![0x70, 0x0e, 0, 0, 0, 7, flags[0], flags[1], 0, length as u8, 0, 0, 0, 0, 0, 0];
        data.extend(clip);
        if reset {
            data.extend(reset_order);
        }
        let mut bytes = Vec::new();
        append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
        append_met_field(&mut bytes, 0xa8bb, b"00000002");
        append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4]);
        append_met_field(&mut bytes, 0xeebb, &data);
        append_met_field(&mut bytes, 0xa9bb, b"00000002");
        append_met_field(&mut bytes, 0xa9a8, b"00000001");
        let mut backing = [0; 128];
        let mut segments = SegmentStore::new();
        segments.provide_metafile_storage(&mut backing);
        segments.set_draw_mode(DrawMode::Retain).unwrap();
        let mut pixels = [0; 120];
        let mut file_clips = [ClipPath::default()];
        let mut caller_clip = ClipPath::default();
        let mut ps = Gpi::new(&mut pixels, 12, 10, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        ps.set_foreground(-2).unwrap();
        let mut request = PlayMetafile {
            printer: None, options: &[], renumbered_segments: None, description: &mut [], scratch: &mut [0; 128],
        };
        Metafile::load(&mut bytes).unwrap().play_with_options(&mut ps, &mut segments, &mut request).unwrap();
        bytes.fill(0);
        assert!(ps.pixels().iter().all(|&pel| pel == 0));
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(1, 1)).unwrap();
        ps.line(Point::new(2, 1)).unwrap();
        ps.line(Point::new(2, 2)).unwrap();
        ps.line(Point::new(1, 2)).unwrap();
        ps.end_path().unwrap();
        ps.set_clip_path(1, FillMode::Alternate, Some(&mut caller_clip)).unwrap();
        assert_eq!(segments.draw_segment(7, &mut ps), Err(GpiError::CAPACITY));
        assert_eq!(ps.point_visible(caller_inside), Ok(true));
        ps.provide_metafile_clip_storage(&mut file_clips);
        segments.draw_segment(7, &mut ps).unwrap();
        assert_eq!(ps.point_visible(file_inside), Ok(inside), "{flags:?}, reset={reset}");
        assert_eq!(ps.point_visible(caller_inside), Ok(outside), "{flags:?}, reset={reset}");
        assert_eq!(ps.pixels().iter().any(|&pel| pel != 0), inside);
        if inside {
            assert_eq!(ps.pel_at(file_inside), Ok(Rgb::WHITE));
        }
    }
}

#[test]
fn metafile_retention_checks_all_names_and_storage_before_drawing() {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::{DrawMode, Element, SegmentStore};

    let mut bytes = named_line_metafile(&[7, 9]);
    let metafile = Metafile::load(&mut bytes).unwrap();
    let mut backing = [0; 20];
    let mut segments = SegmentStore::new();
    segments.provide_metafile_storage(&mut backing);
    segments.open(9).unwrap();
    segments.record(Element::Label(99)).unwrap();
    segments.close().unwrap();
    segments.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
    let mut pixels = [0; 5];
    let mut ps = Gpi::new(&mut pixels, 5, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut request = PlayMetafile {
        printer: None, options: &[],
        renumbered_segments: None,
        description: &mut [],
        scratch: &mut [0; 96],
    };
    assert_eq!(metafile.play_with_options(&mut ps, &mut segments, &mut request), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(segments.segment_names(1, 16).collect::<Vec<_>>(), [9]);
    assert_eq!(segments.element_count(9), Ok(1));
    assert_eq!(ps.position(), Point::default());
    assert_eq!(ps.pixels(), &[0; 5]);

    segments.delete_segment(9).unwrap();
    assert_eq!(metafile.play_with_options(&mut ps, &mut segments, &mut request), Err(GpiError::CAPACITY));
    assert_eq!(segments.segment_names(1, 16).next(), None);
    assert_eq!(ps.position(), Point::default());
    assert_eq!(ps.pixels(), &[0; 5]);
}

fn named_line_metafile(ids: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
    append_met_field(&mut bytes, 0xa8bb, b"00000002");
    append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4]);
    let mut data = Vec::new();
    for &id in ids {
        data.extend([
            0x70, 0x0e, 0, 0, 0, id, 0x51, 0, 0, 18, 0, 0, 0, 0, 0, 0,
            0xa6, 4, 0x40, 2, 0, 0,
            0x21, 4, 1, 0, 0, 0,
            0x81, 4, 3, 0, 0, 0,
        ]);
    }
    append_met_field(&mut bytes, 0xeebb, &data[..13]);
    append_met_field(&mut bytes, 0xeebb, &data[13..]);
    append_met_field(&mut bytes, 0xa9bb, b"00000002");
    append_met_field(&mut bytes, 0xa9a8, b"00000001");
    bytes
}

#[test]
fn metafile_play_can_use_the_original_viewing_transform() {
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::SegmentStore;
    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};
    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
    append_met_field(&mut bytes, 0xa8bb, b"00000002");
    let gdd = bytes.len() + 8;
    let mut descriptor = vec![
        0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 5,
        0x21, 7, 0x08, 0xe0, 0, 0x8f, 0, 5, 4,
        0x21, 28, 0x07, 0xcc, 0x0c, 0x8f,
    ];
    for coefficient in [65536i32, 0, 0, 65536, 4, 0] {
        descriptor.extend(coefficient.to_le_bytes());
    }
    append_met_field(&mut bytes, 0xa6bb, &descriptor);
    append_met_field(&mut bytes, 0xeebb, &[0xc1, 8, 1, 0, 0, 0, 3, 0, 0, 0]);
    append_met_field(&mut bytes, 0xa9bb, b"00000002");
    append_met_field(&mut bytes, 0xa9a8, b"00000001");
    let mut metafile = Metafile::load(&mut bytes).unwrap();
    let mut pixels = [0; 9];
    let mut ps = Gpi::new(&mut pixels, 9, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut app_view = MatrixLf::IDENTITY;
    app_view.0[6] = 1;
    ps.set_viewing_transform(&app_view.0, MatrixMode::Replace).unwrap();
    let mut segments = SegmentStore::new();
    let mut request = PlayMetafile {
        printer: None, options: &[],
        renumbered_segments: None,
        description: &mut [],
        scratch: &mut [0; 12],
    };
    metafile.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 1, 1, 1, 0, 0, 0, 0]);
    assert_eq!(ps.viewing_transform(), app_view);

    request.options = &[0, 4, 0, 0, 0, 2];
    metafile.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    assert_eq!(ps.viewing_transform(), app_view);
    request.options = &[0, 4];
    metafile.set_bits(gdd + 19, &[27]).unwrap();
    assert!(metafile.play_with_options(&mut ps, &mut segments, &mut request).is_err());
    assert_eq!(ps.viewing_transform(), app_view);
    assert_eq!(ps.pixels(), &[0, 0, 1, 1, 1, 0, 0, 0, 0]);

    metafile.set_bits(gdd + 19, &[28]).unwrap();
    metafile.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 1, 1, 1, 1, 1, 1, 0]);
    app_view.0[6] = 4;
    assert_eq!(ps.viewing_transform(), app_view);
}

#[test]
fn metafile_play_can_reset_page_geometry_and_retained_state() {
    use dcpu32_gpi::device::PU_PELS;
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::SegmentStore;
    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, b"00000001\0\0");
    append_met_field(&mut bytes, 0xa8bb, b"00000002");
    append_met_field(&mut bytes, 0xa6bb, &[
        0xf6, 22, 0x60, 0, 4, 0,
        0, 1, 0, 1, 0, 1,
        0, 0, 0, 4, 0, 0, 0, 2, 0, 0, 0, 0,
        0xf7, 7, 0xb0, 0, 0, 0x23, 1, 1, 4,
    ]);
    let orders = bytes.len() + 8;
    append_met_field(&mut bytes, 0xeebb, &[0xd7, 8, 1, 0, 0, 0, 3, 0, 0, 0]);
    append_met_field(&mut bytes, 0xa9bb, b"00000002");
    append_met_field(&mut bytes, 0xa9a8, b"00000001");
    let mut metafile = Metafile::load(&mut bytes).unwrap();
    let mut pixels = [0; 24];
    let mut ps = Gpi::new(&mut pixels, 8, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut segments = SegmentStore::new();
    segments.open(41).unwrap();
    segments.close().unwrap();
    ps.set_tag(30).unwrap();
    ps.set_position(Point::new(7, 2)).unwrap();
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 0, 2],
        renumbered_segments: None, description: &mut [], scratch: &mut [0; 16],
    };
    assert!(metafile.play_with_options(&mut ps, &mut segments, &mut request).is_err());
    assert_eq!(ps.page_viewport(), Rect::new(0, 0, 8, 3));
    assert_eq!(ps.tag(), 30);
    assert!(segments.element_count(41).is_ok());

    request.options = &[0, 4, 0, 3, 2, 2, 3];
    metafile.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    let mut page = Point::default();
    assert_eq!(ps.query_ps(&mut page).unwrap() & 0xfc, PU_PELS);
    assert_eq!(page, Point::new(4, 2));
    assert_eq!(ps.page_viewport(), Rect::new(0, 0, 4, 2));
    assert_eq!(ps.position(), Point::default());
    assert_eq!(ps.tag(), 0);
    assert!(segments.element_count(41).is_err());
    assert_eq!(ps.pixels(), &[0; 24]);

    metafile.set_bits(orders, &[0xc1]).unwrap();
    request.options = &[0, 0, 0, 0, 2];
    metafile.play_with_options(&mut ps, &mut segments, &mut request).unwrap();
    assert_eq!(&ps.pixels()[16..24], &[0, 1, 1, 1, 0, 0, 0, 0]);
}

#[test]
fn metafile_recording_preserves_page_geometry_and_viewing_transform() {
    use dcpu32_gpi::device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, OD_METAFILE, PU_PELS};
    use dcpu32_gpi::metafile::{GraphicsDescriptorInfo, PlayMetafile};
    use dcpu32_gpi::segments::SegmentStore;
    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let size = Point::new(8, 2);
    let mut storage = [0; 832];
    let mut short = [0; 128];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: None, size, colors: &[] }).unwrap();
    let mut view = MatrixLf::IDENTITY;
    view.0[6] = 2;
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.set_viewing_transform(&view.0, MatrixMode::Replace).unwrap();
    ps.set_cp(437).unwrap();
    let mut too_short = MetafileOpen { storage: Some(&mut short), description: b"page" };
    assert_eq!(dc.open_metafile(&mut too_short), Err(GpiError::CAPACITY));
    assert!(too_short.storage.is_some());
    dc.open_metafile(&mut MetafileOpen { storage: Some(&mut storage), description: b"page" }).unwrap();
    let source = dc.presentation().unwrap();
    source.set_position(Point::new(1, 0)).unwrap();
    source.line(Point::new(3, 0)).unwrap();
    let metafile = dc.close_metafile().unwrap();
    let mut info = GraphicsDescriptorInfo::default();
    assert!(metafile.query_graphics_descriptor(&mut info).unwrap());
    assert_eq!(info.ps_options, GPIF_LONG | PU_PELS);
    assert_eq!(info.upper_right, Point::new(8, 2));
    let mut result = [0; 20];
    let mut destination = Gpi::new(&mut result, 10, 2, &palette).unwrap();
    let mut segments = SegmentStore::new();
    let mut request = PlayMetafile {
        printer: None, options: &[0, 4, 0, 3, 2],
        renumbered_segments: None, description: &mut [0xff; 8], scratch: &mut [0; 124],
    };
    metafile.play_with_options(&mut destination, &mut segments, &mut request).unwrap();
    let mut size = Point::default();
    assert_eq!(destination.query_ps(&mut size).unwrap() & 0xfc, PU_PELS);
    assert_eq!(size, Point::new(8, 2));
    assert_eq!(destination.viewing_transform(), view);
    assert_eq!(destination.query_cp(), 437);
    assert_eq!(&destination.pixels()[10..], &[0, 0, 0, 1, 1, 1, 0, 0, 0, 0]);
    assert_eq!(request.description, b"page\0\xff\xff\xff");
}

#[test]
fn vector_symbol_draws_os2_short_coordinate_orders_and_requires_a_terminator() {
    let mut actual_pixels = [0; 24 * 20];
    let mut direct_pixels = [0; 24 * 20];
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut actual = Gpi::new(&mut actual_pixels, 24, 20, &palette).unwrap();
    let mut direct = Gpi::new(&mut direct_pixels, 24, 20, &palette).unwrap();
    let arc = dcpu32_gpi::arc::ArcParams { p: 3, q: 3, r: 0, s: 0 };
    actual.set_arc_params(arc).unwrap();
    direct.set_arc_params(arc).unwrap();
    let mut wire = vec![0, 1, 2, 0xff, 0xff];
    let mut order = |op, points: &[Point], tail: &[u8]| {
        wire.extend_from_slice(&[op, (points.len() * 4 + tail.len()) as u8]);
        for &Point { x, y } in points {
            wire.extend_from_slice(&(x as i16).to_le_bytes());
            wire.extend_from_slice(&(y as i16).to_le_bytes());
        }
        wire.extend_from_slice(tail);
    };
    order(0xc1, &[Point::new(1, 3), Point::new(7, 3)], &[]);
    direct.set_position(Point::new(1, 3)).unwrap();
    direct.line(Point::new(7, 3)).unwrap();
    order(0x81, &[Point::new(9, 4), Point::new(-1, 4)], &[]);
    direct.poly_line(&[Point::new(9, 4), Point::new(-1, 4)]).unwrap();
    order(0xa1, &[], &[2, 0, 2, 2]);
    direct.poly_line(&[Point::new(1, 4), Point::new(3, 6)]).unwrap();
    order(0xe1, &[Point::new(2, 4)], &[3, 0xfe, 2, 1]);
    direct.set_position(Point::new(2, 4)).unwrap();
    direct.poly_line(&[Point::new(5, 2), Point::new(7, 3)]).unwrap();
    let fillet = [Point::new(10, 4), Point::new(11, 6)];
    order(0x85, &fillet, &[]);
    direct.poly_fillet(&fillet).unwrap();
    order(0xc5, &[Point::new(1, 6), fillet[0], fillet[1]], &[]);
    direct.set_position(Point::new(1, 6)).unwrap();
    direct.poly_fillet(&fillet).unwrap();
    let spline = [Point::new(8, 8), Point::new(6, 9), Point::new(8, 12)];
    order(0xa5, &spline, &[]);
    direct.poly_spline(&spline).unwrap();
    order(0xe5, &[Point::new(3, 8), spline[0], spline[1], spline[2]], &[]);
    direct.set_position(Point::new(3, 8)).unwrap();
    direct.poly_spline(&spline).unwrap();
    let through = Point::new(10, 14);
    let end = Point::new(12, 12);
    order(0x86, &[through, end], &[]);
    direct.point_arc(through, end).unwrap();
    order(0xc6, &[spline[2], through, end], &[]);
    direct.set_position(spline[2]).unwrap();
    direct.point_arc(through, end).unwrap();
    let center = Point::new(15, 8);
    let angles = [1 << 16, 0i32, 90 << 16].map(i32::to_le_bytes).concat();
    order(0xa3, &[center], &angles);
    direct.partial_arc(center, 1 << 16, 0, 90 << 16).unwrap();
    order(0xa4, &fillet, &(1i32 << 16).to_le_bytes());
    direct.poly_fillet_sharp(&fillet, &[1 << 16]).unwrap();
    order(0xe4, &[Point::new(1, 6), fillet[0], fillet[1]], &(1i32 << 16).to_le_bytes());
    direct.set_position(Point::new(1, 6)).unwrap();
    direct.poly_fillet_sharp(&fillet, &[1 << 16]).unwrap();

    assert!(actual.vector_symbol(&wire).is_err());
    assert!(actual.vector_symbol(&[0x81, 4, 1, 0, 0xff]).is_err());
    assert!(actual.pixels().iter().all(|&pel| pel == 0));
    assert_eq!(actual.position(), Point::default());
    wire.extend_from_slice(&[0xff, 0x02]);
    assert_eq!(actual.vector_symbol(&wire), Ok(1));
    assert_eq!(actual.pixels(), direct.pixels());
    assert_eq!(actual.position(), direct.position());
    assert_eq!(actual.vector_symbol(&[0x02, 0, 0xff]), Err(GpiError::UNSUPPORTED));
}

#[test]
fn formatter_converts_coordinate_width_and_order_for_all_format_pairs() {
    use dcpu32_gpi::metafile::convert_goca_poly;
    let short_be: &[u8] = &[0xff, 0x80, 0x12, 0x34];
    let short_le: &[u8] = &[0x80, 0xff, 0x34, 0x12];
    let long_be: &[u8] = &[0xff, 0xff, 0xff, 0x80, 0x81, 0x23, 0x12, 0x34];
    let long_le: &[u8] = &[0x80, 0xff, 0xff, 0xff, 0x34, 0x12, 0x23, 0x81];
    let widened_be: &[u8] = &[0xff, 0xff, 0xff, 0x80, 0, 0, 0x12, 0x34];
    let widened_le: &[u8] = &[0x80, 0xff, 0xff, 0xff, 0x34, 0x12, 0, 0];
    for (source_format, source) in (1..=4).zip([short_be, short_le, long_be, long_le]) {
        let expected = if source_format <= 2 {
            [short_be, short_le, widened_be, widened_le]
        } else {
            [short_be, short_le, long_be, long_le]
        };
        for (destination_format, expected) in (1..=4).zip(expected) {
            let mut destination = [0x55; 9];
            assert_eq!(convert_goca_poly(2, source, source_format, &mut destination, destination_format), Ok(expected.len()));
            assert_eq!(&destination[..expected.len()], expected);
            assert!(destination[expected.len()..].iter().all(|&byte| byte == 0x55));
        }
    }

    let mut destination = [0x55; 7];
    assert!(convert_goca_poly(2, short_le, 2, &mut destination, 4).is_err());
    assert!(convert_goca_poly(2, &short_le[..3], 2, &mut destination, 1).is_err());
    assert!(convert_goca_poly(1, short_le, 9, &mut destination, 1).is_err());
    assert_eq!(convert_goca_poly(0, &[], 0, &mut destination, 0), Ok(0));
    assert_eq!(destination, [0x55; 7]);
}

#[test]
fn metafile_reassembles_orders_across_structured_fields() {
    use dcpu32_gpi::metafile::Metafile;
    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, &[]);
    append_met_field(&mut bytes, 0xa8bb, &[]);
    append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0, 0, 0, 0, 0, 0, 4]);
    append_met_field(&mut bytes, 0xeebb, &[0xc1, 8, 1, 0, 1]);
    append_met_field(&mut bytes, 0xeebb, &[0, 4, 0, 1, 0]);
    append_met_field(&mut bytes, 0xa9bb, &[]);
    append_met_field(&mut bytes, 0xa9a8, &[]);
    let mut m = Metafile::load(&mut bytes).unwrap();
    let mut pixels = [0; 10];
    let mut ps = Gpi::new(&mut pixels, 5, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    m.play(&mut ps, &mut [0; 16]).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 1, 1, 1, 0, 0, 0, 0, 0]);
    m.set_bits(2, &[0]).unwrap();
    assert!(m.play(&mut ps, &mut [0; 16]).is_err());
}

#[test]
fn metafile_decodes_fixed_attributes_and_current_and_given_markers() {
    use dcpu32_gpi::metafile::Metafile;
    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, &[]);
    append_met_field(&mut bytes, 0xa8bb, &[]);
    append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0, 0, 0, 0, 0, 0, 4]);
    append_met_field(&mut bytes, 0xeebb, &[0x21, 4, 1, 0, 0, 0, 0x29]);
    append_met_field(
        &mut bytes,
        0xeebb,
        &[
            9, 0x82, 4, 3, 0, 0, 0, 0x18, 8, 0x81, 4, 5, 0, 0, 0, 0xc2, 4, 6, 0, 0, 0, 0x82, 0,
        ],
    );
    append_met_field(&mut bytes, 0xa9bb, &[]);
    append_met_field(&mut bytes, 0xa9a8, &[]);
    let final_length = bytes.len() - 17;
    let mut file = Metafile::load(&mut bytes).unwrap();
    let mut pixels = [0; 8];
    let mut ps = Gpi::new(&mut pixels, 8, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_mix(MixMode::Xor).unwrap();
    file.set_bits(final_length, &[1]).unwrap();
    assert!(file.play(&mut ps, &mut [0; 40]).is_err());
    assert_eq!(ps.pixels(), &[0; 8]);
    assert_eq!(ps.query_marker(), 0);
    file.set_bits(final_length, &[0]).unwrap();
    file.play(&mut ps, &mut [0; 40]).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 0, 1, 0, 0, 0, 0]);
    assert_eq!(ps.position(), Point::new(6, 0));
    assert_eq!(ps.line_style(), dcpu32_gpi::LineStyle::Invisible);
}

#[test]
fn metafile_set_pel_uses_a_long_point_and_does_not_move_the_pen() {
    use dcpu32_gpi::{
        metafile::{CoordinateFormat, Metafile, Recorder},
        segments::SegmentStore,
    };

    let order = [0xd5, 10, 0x80, 1, 3, 0, 0, 0, 0, 0, 0, 0];
    let mut storage = [0; 128];
    let mut recorder = Recorder::begin(&mut storage).unwrap();
    recorder.set_pel(Point::new(3, 0)).unwrap();
    let recorded = recorder.finish().unwrap();
    assert!(recorded.bytes().windows(order.len()).any(|bytes| bytes == order));

    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, &[]);
    append_met_field(&mut bytes, 0xa8bb, &[]);
    append_met_field(&mut bytes, 0xa6bb, &[0xf7, 7, 0, 0, 0, 0, 0, 0, 4]);
    append_met_field(&mut bytes, 0xeebb, &order);
    append_met_field(&mut bytes, 0xa9bb, &[]);
    append_met_field(&mut bytes, 0xa9a8, &[]);
    let mut file = Metafile::load(&mut bytes).unwrap();
    let order_at = file.bytes().windows(order.len()).position(|bytes| bytes == order).unwrap();
    let mut pixels = [0; 4];
    let mut ps = Gpi::new(&mut pixels, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let pen = Point::new(1, 0);
    ps.set_position(pen).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_mix(MixMode::Xor).unwrap();
    file.play(&mut ps, &mut [0; 16]).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 0, 1]);
    assert_eq!(ps.position(), pen);
    recorded.play(&mut ps, &mut [0; 16]).unwrap();
    assert_eq!(ps.pixels(), &[0; 4]);
    assert_eq!(ps.position(), pen);

    file.set_bits(order_at + 1, &[9]).unwrap();
    assert_eq!(file.play(&mut ps, &mut [0; 16]), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.pixels(), &[0; 4]);
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    let mut used = 0;
    assert_eq!(
        store.put_data(CoordinateFormat::PcLong, &order, &mut used, &mut ps),
        Err(GpiError::UNSUPPORTED)
    );
    assert_eq!(used, 0);
}

#[test]
fn relative_metafile_orders_start_at_app_position_and_validate_overflow_before_drawing() {
    use dcpu32_gpi::metafile::Recorder;
    let mut storage = [0; 160];
    let mut r = Recorder::begin(&mut storage).unwrap();
    r.relative_line(-2, 1).unwrap();
    r.relative_line(0, -1).unwrap();
    let m = r.finish().unwrap();
    let mut pixels = [0; 8];
    let mut ps = Gpi::new(&mut pixels, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_position(Point::new(i32::MIN, 0)).unwrap();
    assert!(m.play(&mut ps, &mut [0; 8]).is_err());
    assert_eq!(ps.pixels(), &[0; 8]);
    ps.set_position(Point::new(3, 0)).unwrap();
    m.play(&mut ps, &mut [0; 8]).unwrap();
    assert_eq!(ps.position(), Point::new(1, 0));
    assert_eq!(ps.pixels(), &[0, 1, 1, 0, 0, 1, 0, 1]);
}

#[test]
fn relative_polyline_with_explicit_origin_uses_signed_byte_pairs_after_wide_point() {
    use dcpu32_gpi::metafile::Metafile;
    let mut bytes = Vec::new();
    for (kind, body) in [
        (0xa8a8u16, &[][..]),
        (0xa8bb, &[]),
        (
            0xeebb,
            &[0xe1, 12, 3, 0, 0, 0, 0, 0, 0, 0, 0xfe, 1, 0, 0xff],
        ),
        (0xa9bb, &[]),
        (0xa9a8, &[]),
    ] {
        append_met_field(&mut bytes, kind, body);
    }
    let file = Metafile::load(&mut bytes).unwrap();
    let mut pixels = [0; 8];
    let mut ps = Gpi::new(&mut pixels, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    file.play(&mut ps, &mut [0; 14]).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 1, 0, 0, 1, 0, 1]);
    assert_eq!(ps.position(), Point::new(1, 0));
}

#[test]
fn bitmap_info_transfers_bottom_up_dword_padded_scanlines() {
    use dcpu32_gpi::bitmap::BitmapInfo;
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut pixels = [0; 6];
    let mut ps = Gpi::new(&mut pixels, 3, 2, &palette).unwrap();
    let info = BitmapInfo::parse(&[12, 0, 0, 0, 3, 0, 2, 0, 1, 0, 1, 0]).unwrap();
    ps.set_bitmap_bits(0, 2, info, &palette, &[0x80, 1, 1, 1, 0x60, 2, 2, 2])
        .unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 1, 1, 0, 0]);
    let mut data = [255; 8];
    let mut colors = [Rgb::WHITE; 2];
    ps.query_bitmap_bits(0, 2, 1, &mut colors, &mut data)
        .unwrap();
    assert_eq!(colors, palette);
    assert_eq!(data, [0x80, 0, 0, 0, 0x60, 0, 0, 0]);
}

#[test]
fn poly_spline_passes_midpoint_and_preserves_final_endpoint_rule() {
    let mut pixels = [0; 81];
    let mut ps = Gpi::new(&mut pixels, 9, 9, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let controls = [Point::new(0, 8), Point::new(8, 8), Point::new(8, 0)];
    assert!(ps.poly_spline(&controls[..2]).is_err());
    ps.poly_spline(&controls).unwrap();
    assert_eq!(ps.position(), controls[2]);
    assert_eq!(ps.pixels()[2 * 9 + 4], 1);
    assert_eq!(ps.pixels()[8 * 9 + 8], 0);
}

#[test]
fn point_arc_fits_an_ellipse_and_follows_the_intermediate_point() {
    use dcpu32_gpi::arc::ArcParams;
    let mut pixels = [0; 400];
    let mut ps = Gpi::new(&mut pixels, 20, 20, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_arc_params(ArcParams { p: 2, q: 1, r: 0, s: 0 }).unwrap();
    let start = Point::new(18, 10);
    let through = Point::new(2, 10);
    let end = Point::new(10, 14);
    ps.set_position(start).unwrap();
    ps.point_arc(through, end).unwrap();
    assert_eq!(ps.position(), end);
    for point in [start, through, Point::new(10, 6), Point::new(9, 14), end] {
        assert_eq!(ps.pel_at(point), Ok(Rgb::WHITE), "{point:?}");
    }
    assert_eq!(ps.pel_at(Point::new(10, 10)), Ok(Rgb::BLACK));

    ps.set_position(Point::new(1, 1)).unwrap();
    ps.point_arc(Point::new(4, 1), Point::new(2, 1)).unwrap();
    assert_eq!(ps.pel_at(Point::new(4, 1)), Ok(Rgb::WHITE));
    assert_eq!(ps.position(), Point::new(2, 1));
}

#[test]
fn collinear_point_arc_includes_the_ends_and_mixes_overlapping_legs_twice() {
    let mut pixels = [0; 8 * 4];
    let mut ps = Gpi::new(&mut pixels, 8, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_mix(MixMode::Invert).unwrap();
    for (row, [start, through, end], lit) in [
        (0, [1, 3, 5], 0b0011_1110),
        (1, [1, 5, 3], 0b0000_0110),
        (2, [1, 5, 1], 0),
        (3, [3, 3, 3], 0b0000_1000),
    ] {
        ps.set_position(Point::new(start, row)).unwrap();
        ps.point_arc(Point::new(through, row), Point::new(end, row)).unwrap();
        assert_eq!(ps.position(), Point::new(end, row));
        for x in 0..8 {
            let expected = if lit & (1 << x) == 0 { Rgb::BLACK } else { Rgb::WHITE };
            assert_eq!(ps.pel_at(Point::new(x, row)), Ok(expected), "({x},{row})");
        }
    }
}

#[test]
fn arc_parameters_connect_partial_arc_and_preserve_full_arc_center() {
    use dcpu32_gpi::arc::ArcParams;
    let mut pixels = [0; 17 * 17];
    let mut ps = Gpi::new(&mut pixels, 17, 17, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let center = Point::new(8, 8);
    let params = ArcParams {
        p: 3,
        q: -2,
        r: 1,
        s: 0,
    };
    assert_eq!(ps.arc_params(), ArcParams::CIRCLE);
    let saved = ps.save().unwrap();
    ps.set_arc_params(params).unwrap();
    ps.set_position(center).unwrap();
    ps.partial_arc(center, 1 << 16, 0, 450 << 16).unwrap();
    assert_eq!(ps.position(), Point::new(9, 6));
    assert_eq!(ps.pel_at(Point::new(10, 8)).unwrap(), Rgb::WHITE);
    ps.restore(saved).unwrap();
    assert_eq!(ps.arc_params(), ArcParams::CIRCLE);
    ps.erase();
    ps.set_position(center).unwrap();
    ps.full_arc(BoxStyle::Fill, 4 << 16).unwrap();
    assert_eq!(ps.position(), center);
    assert_eq!(ps.pel_at(center).unwrap(), Rgb::WHITE);
    assert_eq!(ps.pel_at(Point::new(12, 12)).unwrap(), Rgb::BLACK);
    assert!(ps.full_arc(BoxStyle::Frame, 0).is_err());
}

#[test]
fn fillet_sharpness_controls_the_midpoint_and_joins_follow_the_control_polygon() {
    let mut pixels = [0; 17 * 17];
    let mut ps = Gpi::new(&mut pixels, 17, 17, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let pair = [Point::new(8, 12), Point::new(16, 0)];
    for (weight, height) in [(0, 0), (1 << 16, 6), (3 << 16, 9)] {
        ps.erase();
        ps.set_position(Point::new(0, 0)).unwrap();
        ps.poly_fillet_sharp(&pair, &[weight]).unwrap();
        assert_eq!(ps.pel_at(Point::new(8, height)).unwrap(), Rgb::WHITE);
        assert_eq!(ps.position(), pair[1]);
    }
    ps.erase();
    ps.set_position(Point::new(0, 0)).unwrap();
    ps.poly_fillet(&[Point::new(0, 12), Point::new(16, 12), pair[1]])
        .unwrap();
    assert_eq!(ps.pel_at(Point::new(8, 12)).unwrap(), Rgb::WHITE);
    assert_eq!(ps.position(), pair[1]);
}

#[test]
fn smooth_fillet_uses_quarter_ellipse_geometry() {
    use dcpu32_gpi::{segments::SegmentStore, DCTL_BOUNDARY, DCTL_DISPLAY};
    let segments = SegmentStore::new();
    let mut pixels = [0; 4];
    let mut ps = Gpi::new(&mut pixels, 2, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_draw_control(&segments, DCTL_BOUNDARY, 1).unwrap();
    ps.set_draw_control(&segments, DCTL_DISPLAY, 0).unwrap();

    for (height, smooth_max, sharp_max) in [(8, 3, 4), (16, 7, 8), (10_000, 4142, 5000)] {
        let points = [Point::new(8, height), Point::new(16, 0)];
        ps.set_position(Point::default()).unwrap();
        ps.poly_fillet(&points).unwrap();
        assert_eq!(ps.query_boundary_data(), Ok(Rect::new(0, 0, 16, smooth_max)));
        assert_eq!(ps.position(), points[1]);

        ps.reset_boundary_data().unwrap();
        ps.set_position(Point::default()).unwrap();
        ps.poly_fillet_sharp(&points, &[1 << 16]).unwrap();
        assert_eq!(ps.query_boundary_data(), Ok(Rect::new(0, 0, 16, sharp_max)));
        assert_eq!(ps.position(), points[1]);
        ps.reset_boundary_data().unwrap();
    }
}

#[test]
fn fillets_draw_the_final_pel_and_share_joints_until_the_pen_moves() {
    let mut surface = [0; 17 * 9];
    let mut ps = Gpi::new(&mut surface, 17, 9, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let start = Point::default();
    let end = Point::new(16, 0);
    let joint = Point::new(8, 8);
    let control_a = Point::new(4, 8);
    let control_b = Point::new(12, 8);
    ps.set_mix(MixMode::Xor).unwrap();
    ps.poly_fillet(&[control_a, control_b, end]).unwrap();
    assert_eq!(ps.pel_at(end), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(joint), Ok(Rgb::WHITE));

    #[derive(Clone, Copy, Debug)]
    enum Primitive {
        Line,
        Smooth,
        Sharp,
    }
    use Primitive::{Line, Sharp, Smooth};
    let draw = |ps: &mut Gpi<'_>, primitive, control, end| match primitive {
        Line => ps.line(end),
        Smooth => ps.poly_fillet(&[control, end]),
        Sharp => ps.poly_fillet_sharp(&[control, end], &[1 << 16]),
    };
    for (first, second, move_pen) in [
        (Smooth, Smooth, false),
        (Smooth, Smooth, true),
        (Sharp, Sharp, false),
        (Sharp, Sharp, true),
        (Line, Smooth, false),
        (Smooth, Line, false),
    ] {
        ps.erase();
        ps.set_position(start).unwrap();
        draw(&mut ps, first, control_a, joint).unwrap();
        if move_pen {
            ps.set_position(joint).unwrap();
        }
        draw(&mut ps, second, control_b, end).unwrap();
        let expected = if move_pen { Rgb::BLACK } else { Rgb::WHITE };
        assert_eq!(ps.pel_at(end), Ok(Rgb::WHITE), "{first:?} to {second:?}");
        assert_eq!(ps.pel_at(joint), Ok(expected), "{first:?} to {second:?}");
    }
}

#[test]
fn bitmap_fillets_match_ega_coverage_and_line_styles() {
    use dcpu32_gpi::{
        bitmap::BitmapInfo, device::PU_PELS, metafile::CoordinateFormat::PcShort,
        segments::SegmentStore, LineStyle, DCTL_CORRELATE,
    };
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut surface = [0; 18 * 8];
    let mut raster = [0; 12 * 8];
    let mut palette = [Rgb::BLACK; 16];
    let mut segments = SegmentStore::new();
    let mut ps = Gpi::new_memory(&mut surface, 18, 8, &colors).unwrap();
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 18, height: 8, bits: 4 }, None, &mut raster, &mut palette,
    ).unwrap());
    ps.set_ps(&mut segments, Point::default(), PU_PELS).unwrap();
    ps.set_bitmap(&mut bitmap).unwrap();
    ps.set_foreground(-2).unwrap();

    let rows = |ps: &Gpi<'_>| -> [u32; 5] {
        core::array::from_fn(|y| (0..18).fold(0, |row, x| {
            row | (u32::from(ps.pel_at(Point::new(x, y as i32)) == Ok(Rgb::WHITE)) << x)
        }))
    };
    let points = [Point::new(8, 8), Point::new(16, 0)];
    let solid = [0x10001, 0x8002, 0x701c, 0xfe0, 0];
    // Each bit denotes an inked pel in the corresponding EGA scanline.
    for (style, sharp, mask) in [
        (LineStyle::Solid, false, solid),
        (LineStyle::Solid, true, [0x10001, 0x8002, 0x600c, 0x1830, 0x7c0]),
        (LineStyle::Dot, false, [0x1, 0x2, 0x7000, 0x1e0, 0]),
        (LineStyle::ShortDash, false, [0x10001, 0x8002, 0x701c, 0, 0]),
        (LineStyle::Alternate, false, [0x10001, 0, 0x5014, 0x540, 0]),
        (LineStyle::Invisible, false, [0; 5]),
    ] {
        ps.erase();
        ps.set_line_style(style).unwrap();
        ps.set_position(Point::default()).unwrap();
        if sharp {
            ps.poly_fillet_sharp(&points, &[1 << 16]).unwrap();
        } else {
            ps.poly_fillet(&points).unwrap();
        }
        assert_eq!(rows(&ps), mask, "{style:?}, sharp {sharp}");
        assert_eq!(ps.position(), points[1]);
    }

    ps.erase();
    ps.set_line_style(LineStyle::Solid).unwrap();
    ps.set_position(Point::default()).unwrap();
    let orders = [0x85, 8, 8, 0, 8, 0, 16, 0, 0, 0];
    segments.put_data(PcShort, &orders, &mut 0, &mut ps).unwrap();
    assert_eq!(rows(&ps), solid);

    ps.erase();
    ps.set_clip(Rect::new(0, 0, 9, 8)).unwrap();
    ps.set_draw_control(&segments, DCTL_CORRELATE, 1).unwrap();
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).unwrap();
    for (pel, status) in [(Point::new(5, 3), 2), (points[1], 1)] {
        ps.set_position(Point::default()).unwrap();
        ps.set_pick_aperture_position(pel).unwrap();
        assert_eq!(ps.draw_status(|ps| ps.poly_fillet(&points)), Ok(status));
    }
    ps.reset_clip(Rect::new(0, 0, 18, 8)).unwrap();
    assert_eq!(rows(&ps), solid.map(|mask| mask & 0x1ff));
}

#[test]
fn bitmap_fillet_bounds_inverse_map_the_unclipped_device_rectangle() {
    use dcpu32_gpi::{
        bitmap::BitmapInfo, device::PU_PELS, segments::SegmentStore, transform::MatrixMode,
        GpiError, DCTL_BOUNDARY,
    };
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut surface = [0; 18 * 12];
    let mut raster = [0; 12 * 12];
    let mut palette = [Rgb::BLACK; 16];
    let mut segments = SegmentStore::new();
    let mut ps = Gpi::new_memory(&mut surface, 18, 12, &colors).unwrap();
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 18, height: 12, bits: 4 }, None, &mut raster, &mut palette,
    ).unwrap());
    ps.set_ps(&mut segments, Point::default(), PU_PELS).unwrap();
    ps.set_bitmap(&mut bitmap).unwrap();
    ps.set_foreground(-2).unwrap();

    let points = [Point::new(8, 8), Point::new(16, 0)];
    let shear = [32768, 32768, 0, 0, 65536, 0, 4, 0, 1];
    let expected = [
        (4, 0), (4, 1), (5, 2), (5, 3), (6, 4), (6, 5), (7, 6), (8, 7),
        (9, 8), (12, 8), (10, 9), (11, 9),
    ];
    let pels = |ps: &Gpi<'_>| {
        (0..12).flat_map(|y| (0..18).map(move |x| (x, y)))
            .filter(|&(x, y)| ps.pel_at(Point::new(x, y)) == Ok(Rgb::WHITE))
            .collect::<Vec<_>>()
    };
    ps.set_draw_control(&segments, DCTL_BOUNDARY, 1).unwrap();
    for (model, view, bounds) in [
        (&shear[..], &[][..], Rect::new(4, 0, 12, 9)),
        (&[][..], &shear[..], Rect::new(0, -8, 16, 9)),
    ] {
        ps.erase();
        ps.set_model_transform(model, MatrixMode::Replace).unwrap();
        ps.set_default_view(view, MatrixMode::Replace).unwrap();
        ps.reset_boundary_data().unwrap();
        ps.set_position(Point::default()).unwrap();
        ps.poly_fillet(&points).unwrap();
        assert_eq!(ps.query_boundary_data(), Ok(bounds));
        ps.set_model_transform(&[], MatrixMode::Replace).unwrap();
        ps.set_default_view(&[], MatrixMode::Replace).unwrap();
        assert_eq!(pels(&ps), expected);
    }

    ps.erase();
    ps.reset_clip(Rect::new(0, 10, 18, 12)).unwrap();
    ps.set_default_view(&shear, MatrixMode::Replace).unwrap();
    ps.reset_boundary_data().unwrap();
    ps.set_position(Point::default()).unwrap();
    ps.poly_fillet(&points).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(0, -8, 16, 9)));
    ps.set_default_view(&[], MatrixMode::Replace).unwrap();
    ps.reset_clip(Rect::new(0, 0, 18, 12)).unwrap();
    assert!(pels(&ps).is_empty());

    let singular = [65536, 0, 0, 0, 0, 0, 0, 5, 1];
    ps.set_default_view(&singular, MatrixMode::Replace).unwrap();
    ps.reset_boundary_data().unwrap();
    let empty = ps.query_boundary_data().unwrap();
    ps.set_position(Point::default()).unwrap();
    assert_eq!(ps.poly_fillet(&points), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.query_boundary_data(), Ok(empty));
    assert_eq!(ps.position(), Point::default());
    ps.set_default_view(&[], MatrixMode::Replace).unwrap();
    assert!(pels(&ps).is_empty());

    ps.set_draw_control(&segments, DCTL_BOUNDARY, 0).unwrap();
    ps.set_default_view(&singular, MatrixMode::Replace).unwrap();
    ps.poly_fillet(&points).unwrap();
    ps.set_default_view(&[], MatrixMode::Replace).unwrap();
    assert_eq!(pels(&ps), (0..=16).map(|x| (x, 5)).collect::<Vec<_>>());
}

#[test]
fn cosmetic_pattern_continues_across_vertices_and_restarts_at_move() {
    use dcpu32_gpi::LineStyle;
    let mut pixels = [0; 12];
    let mut ps = Gpi::new(&mut pixels, 12, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_line_style(LineStyle::from_os2(9)).unwrap();
    ps.poly_line(&[Point::new(3, 0), Point::new(7, 0)]).unwrap();
    ps.set_position(Point::new(7, 0)).unwrap();
    ps.line(Point::new(10, 0)).unwrap();
    ps.set_line_style(LineStyle::from_os2(8)).unwrap();
    ps.line(Point::new(12, 0)).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 1, 0, 1, 0, 1, 1, 0, 1, 0, 0]);
}

#[test]
fn clip_paths_close_figures_include_edges_and_survive_save_restore() {
    use dcpu32_gpi::{
        path::{ClipPath, FillMode},
        region::RegionKind,
    };
    let (mut first, mut second) = (ClipPath::default(), ClipPath::default());
    let mut pixels = [0; 64];
    let mut ps = Gpi::new(&mut pixels, 8, 8, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.begin_path(1).unwrap();
    ps.set_position(Point::new(1, 1)).unwrap();
    ps.poly_line(&[Point::new(6, 1), Point::new(1, 6)]).unwrap();
    ps.end_path().unwrap();
    ps.set_clip_path(1, FillMode::Alternate, Some(&mut first))
        .unwrap();
    assert!(ps.fill_path(1, FillMode::Alternate).is_err());
    assert_eq!(
        ps.query_clip_box().unwrap(),
        (RegionKind::Complex, Rect::new(1, 1, 7, 7))
    );
    ps.save().unwrap();
    ps.begin_path(1).unwrap();
    ps.set_position(Point::new(3, 3)).unwrap();
    ps.draw_box(Point::new(7, 7), BoxStyle::Frame).unwrap();
    ps.end_path().unwrap();
    ps.set_clip_path(1, FillMode::Winding, Some(&mut second))
        .unwrap();
    assert!(ps.point_visible(Point::new(3, 4)).unwrap());
    use dcpu32_gpi::region::Coverage;
    assert_eq!(
        ps.rect_visible(Rect::new(3, 3, 4, 4)).unwrap(),
        Coverage::Inside
    );
    assert_eq!(
        ps.rect_visible(Rect::new(3, 3, 5, 5)).unwrap(),
        Coverage::Partial
    );
    assert_eq!(
        ps.rect_visible(Rect::new(4, 4, 6, 6)).unwrap(),
        Coverage::Outside
    );
    assert!(!ps.point_visible(Point::new(4, 4)).unwrap());
    assert_eq!(ps.query_clip_box().unwrap().1, Rect::new(3, 3, 5, 5));
    ps.set_clip_path(0, FillMode::Alternate, None).unwrap();
    assert!(ps.point_visible(Point::new(7, 7)).unwrap());
    ps.restore(-1).unwrap();
    assert!(ps.point_visible(Point::new(1, 6)).unwrap());
    assert!(!ps.point_visible(Point::new(6, 6)).unwrap());
}

#[test]
fn rectangle_exclusion_and_world_vector_offset_select_disjoint_device_regions() {
    use dcpu32_gpi::{
        region::{Region, RegionKind},
        transform::MatrixMode,
    };
    let (mut first, mut second, mut third) =
        (Region::default(), Region::default(), Region::default());
    let mut pixels = [0; 12 * 4];
    let mut ps = Gpi::new(&mut pixels, 12, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.intersect_clip_rectangle(Rect::new(2, 0, 8, 4), &mut first)
        .unwrap();
    assert_eq!(
        ps.exclude_clip_rectangle(Rect::new(4, 0, 6, 4), &mut second)
            .unwrap(),
        RegionKind::Complex
    );
    ps.set_model_transform(
        &[2 << 16, 0, 0, 0, 1 << 16, 0, 2, 0, 1],
        MatrixMode::Replace,
    )
    .unwrap();
    ps.offset_clip_region(Point::new(1, 0), &mut third).unwrap();
    assert_eq!(
        ps.query_clip_box().unwrap(),
        (RegionKind::Complex, Rect::new(1, 0, 4, 4))
    );
    assert!(ps.point_visible(Point::new(1, 1)).unwrap());
    assert!(!ps.point_visible(Point::new(2, 1)).unwrap());
    assert!(ps.point_visible(Point::new(3, 1)).unwrap());
}

#[test]
fn segment_commands_reject_unfinished_brackets_and_unnamed_dynamics() {
    use dcpu32_gpi::segments::{DrawMode, SegmentAttr, SegmentChange, SegmentStore};
    let mut pixels = [0; 24];
    let mut ps = Gpi::new(&mut pixels, 8, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut segments = SegmentStore::new();
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, true);
    assert_eq!(
        ps.change_segment(&mut segments, SegmentChange::Open(0)),
        Err(GpiError::INVALID_PARAMETER)
    );
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    ps.change_segment(&mut segments, SegmentChange::Open(0)).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Close).unwrap();
    assert_eq!(segments.segment_names(1, u32::MAX).count(), 0);

    ps.begin_path(1).unwrap();
    assert_eq!(
        ps.change_segment(&mut segments, SegmentChange::DrawingMode(DrawMode::Draw)),
        Err(GpiError::INVALID_PARAMETER)
    );
    assert_eq!(
        ps.change_segment(&mut segments, SegmentChange::Open(3)),
        Err(GpiError::INVALID_PARAMETER)
    );
    ps.end_path().unwrap();
    ps.change_segment(&mut segments, SegmentChange::Open(3)).unwrap();
    ps.begin_path(1).unwrap();
    assert_eq!(
        ps.change_segment(&mut segments, SegmentChange::Delete(3)),
        Err(GpiError::INVALID_PARAMETER)
    );
    assert_eq!(segments.open_segment(), Some(3));
    ps.end_path().unwrap();
    ps.change_segment(&mut segments, SegmentChange::Delete(3)).unwrap();
    assert_eq!(segments.open_segment(), None);
}

#[test]
fn restore_requires_the_same_open_path_bracket() {
    let mut pixels = [0; 24];
    let mut ps = Gpi::new(&mut pixels, 8, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let outer = ps.save().unwrap();
    ps.begin_path(1).unwrap();
    let inner = ps.save().unwrap();
    let position = Point::new(1, 1);
    ps.set_position(position).unwrap();
    assert_eq!(ps.restore(outer), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.position(), position);
    assert_eq!(ps.save_depth(), 2);
    ps.restore(-1).unwrap();
    assert_eq!(ps.position(), Point::default());
    let old_bracket = ps.save().unwrap();
    assert_eq!(old_bracket, inner);
    ps.end_path().unwrap();
    ps.begin_path(1).unwrap();
    assert_eq!(ps.restore(old_bracket), Err(GpiError::INVALID_PARAMETER));
    ps.end_path().unwrap();
    ps.restore(outer).unwrap();
    assert_eq!(ps.save_depth(), 0);
}

#[test]
fn selected_clip_handle_is_released_and_save_restores_its_identity() {
    use dcpu32_gpi::region::{ClipEdit, RegionKind};
    let (first, extra, foreign);
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let (mut pixels, mut other_pixels) = ([0; 24], [0; 24]);
    let mut ps = Gpi::new(&mut pixels, 8, 3, &palette).unwrap();
    let mut other = Gpi::new(&mut other_pixels, 8, 3, &palette).unwrap();
    first = ps.create_region(&[Rect::new(1, 0, 7, 3)]).unwrap();
    extra = ps.create_region(&[]).unwrap();
    foreign = other.create_region(&[]).unwrap();
    let (kind, previous) = ps.select_clip_region(Some(&first)).unwrap();
    assert_eq!(kind, RegionKind::Simple);
    assert!(previous.is_none());
    assert_eq!(ps.destroy_region(&first), Err(GpiError::INVALID_HANDLE));
    assert_eq!(ps.select_clip_region(Some(&foreign)).unwrap_err(), GpiError::INVALID_HANDLE);
    let saved = ps.save().unwrap();
    assert_eq!(ps.edit_clip_region(ClipEdit::Exclude(Rect::new(3, 0, 5, 3)), None),
        Ok(RegionKind::Complex));
    assert!(!ps.point_visible(Point::new(3, 1)).unwrap());
    assert!(core::ptr::eq(ps.select_clip_region(None).unwrap().1.unwrap(), &first));
    assert!(ps.point_visible(Point::new(3, 1)).unwrap());
    assert!(ps.resolve_region(&first).is_ok());
    assert_eq!(ps.edit_clip_region(ClipEdit::Intersect(Rect::new(3, 0, 5, 3)), Some(&extra)),
        Ok(RegionKind::Simple));
    assert!(ps.point_visible(Point::new(3, 1)).unwrap());
    ps.restore(saved).unwrap();
    assert!(core::ptr::eq(ps.clip_region_handle().unwrap(), &first));
    assert!(!ps.point_visible(Point::new(3, 1)).unwrap());
}

#[test]
fn region_rectangle_pages_follow_leading_edges_and_clip_to_bounds() {
    use dcpu32_gpi::region::{Region, RegionRectControl};
    let rects = [
        Rect::new(0, 0, 2, 2),
        Rect::new(4, 0, 6, 2),
        Rect::new(0, 4, 2, 6),
        Rect::new(4, 4, 6, 6),
    ];
    let region = Region::from_rects(&rects).unwrap();
    let mut out = [Rect::default(); 2];
    for (direction, x, y) in [(1, 4, 4), (2, 0, 4), (3, 4, 0), (4, 0, 0)] {
        let mut ctrl = RegionRectControl {
            start: 2,
            count: 2,
            returned: 0,
            direction,
        };
        region
            .query_rectangles(Some(Rect::new(0, 0, 5, 5)), &mut ctrl, &mut out)
            .unwrap();
        assert_eq!(ctrl.returned, 2);
        assert_eq!(out[0], Rect::new(x, y, (x + 2).min(5), (y + 2).min(5)));
        ctrl.start = 5;
        region.query_rectangles(None, &mut ctrl, &mut out).unwrap();
        assert_eq!(ctrl.returned, 0);
    }
}

#[test]
fn graphics_field_is_in_page_units_and_tracks_the_viewport() {
    use dcpu32_gpi::transform::MatrixMode;
    let mut pixels = [0; 64];
    let mut ps = Gpi::new(&mut pixels, 8, 8, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let field = Rect::new(0, 0, 4, 4);
    ps.set_graphics_field(field).unwrap();
    ps.set_model_transform(
        &[1 << 16, 0, 0, 0, 1 << 16, 0, 2, 0, 1],
        MatrixMode::Replace,
    )
    .unwrap();
    assert!(ps.point_visible(Point::new(1, 1)).unwrap());
    assert!(!ps.point_visible(Point::new(2, 1)).unwrap());
    ps.save().unwrap();
    ps.set_page_viewport(Rect::new(2, 2, 6, 6)).unwrap();
    assert_eq!(ps.graphics_field(), field);
    assert_eq!(ps.query_clip_box().unwrap().1, Rect::new(-2, 0, 2, 4));
    assert_eq!(ps.query_device_clip_box().unwrap().1, Rect::new(2, 2, 4, 4));
    assert!(ps.set_graphics_field(Rect::new(4, 4, 2, 2)).is_err());
    ps.restore(-1).unwrap();
    assert_eq!(ps.page_viewport(), Rect::new(0, 0, 8, 8));
    assert_eq!(ps.graphics_field(), field);
}

#[test]
fn model_space_limits_preserve_open_edges_after_reflection() {
    use dcpu32_gpi::transform::MatrixMode;
    let mut pixels = [0; 64];
    let mut ps = Gpi::new(&mut pixels, 8, 8, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_viewing_limits(Some(Rect::new(1, 1, 4, 4))).unwrap();
    ps.set_viewing_transform(
        &[-(1 << 16), 0, 0, 0, 1 << 16, 0, 6, 0, 1],
        MatrixMode::Replace,
    )
    .unwrap();
    assert!(ps.point_visible(Point::new(1, 1)).unwrap());
    assert!(!ps.point_visible(Point::new(4, 1)).unwrap());
    assert!(!ps.point_visible(Point::new(3, 4)).unwrap());
    ps.set_model_transform(
        &[1 << 16, 0, 0, 0, 1 << 16, 0, 2, 0, 1],
        MatrixMode::Replace,
    )
    .unwrap();
    assert!(ps.point_visible(Point::new(0, 1)).unwrap());
    assert!(!ps.point_visible(Point::new(2, 1)).unwrap());
    ps.set_viewing_limits(None).unwrap();
    assert!(ps.point_visible(Point::new(2, 1)).unwrap());
}

#[test]
fn region_combination_constants_use_os2_values() {
    use dcpu32_gpi::region::{CombineMode::*, Region};
    let a = Region::from_rects(&[Rect::new(0, 0, 2, 1)]).unwrap();
    let b = Region::from_rects(&[Rect::new(1, 0, 3, 1)]).unwrap();
    for (mode, code, pels) in [
        (Or, 1, [true, true, true]),
        (Copy, 2, [true, true, false]),
        (Xor, 4, [true, false, true]),
        (And, 6, [false, true, false]),
        (Diff, 7, [true, false, false]),
    ] {
        assert_eq!(mode as i32, code);
        let region = a.combine(&b, mode).unwrap();
        assert_eq!([0, 1, 2].map(|x| region.contains(Point::new(x, 0))), pels);
    }
}

#[test]
fn markers_share_position_and_clipping_but_ignore_line_style() {
    let mut buffer = [0; 81];
    let mut ps = Gpi::new(&mut buffer, 9, 9, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_line_style(dcpu32_gpi::LineStyle::Invisible).unwrap();
    ps.set_clip(Rect::new(2, 2, 7, 7)).unwrap();
    ps.set_marker(2).unwrap();
    ps.save().unwrap();
    ps.set_marker_box(3 << 16, 3 << 16).unwrap();
    ps.set_marker(9).unwrap();
    ps.restore(-1).unwrap();
    assert_eq!(
        (ps.query_marker(), ps.marker_box()),
        (2, (7 << 16, 7 << 16))
    );
    ps.poly_marker(&[Point::new(-20, -20), Point::new(4, 4)])
        .unwrap();
    assert_eq!(ps.position(), Point::new(4, 4));
    for (i, &pel) in ps.pixels().iter().enumerate() {
        let (x, y) = (i % 9, i / 9);
        assert_eq!(
            pel != 0,
            (x == 4 && (2..7).contains(&y)) || (y == 4 && (2..7).contains(&x))
        );
    }
    ps.set_marker(64).unwrap();
    ps.marker(Point::new(6, 6)).unwrap();
    assert_eq!(ps.position(), Point::new(6, 6));
    assert_eq!(ps.pixels().iter().filter(|&&p| p != 0).count(), 9);
}

#[test]
fn fractional_marker_box_rotates_and_scales_about_its_center() {
    use dcpu32_gpi::transform::MatrixMode;
    let mut buffer = [0; 81];
    let mut ps = Gpi::new(&mut buffer, 9, 9, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_model_transform(
        &[0, 2 << 16, 0, -(2 << 16), 0, 0, 4, 4, 1],
        MatrixMode::Replace,
    )
    .unwrap();
    ps.set_marker_box(5 << 15, 3 << 15).unwrap();
    ps.set_marker(8).unwrap();
    ps.marker(Point::new(0, 0)).unwrap();
    for (i, &pel) in ps.pixels().iter().enumerate() {
        assert_eq!(
            pel != 0,
            (3..=5).contains(&(i % 9)) && (2..=6).contains(&(i / 9))
        );
    }
}

#[test]
fn preserved_marker_box_round_trips_and_restores_marker_size() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcShort, S370Short},
        segments::SegmentStore,
        AM_PRESERVE,
    };
    let mut buffer = [0; 19 * 9];
    let mut ps = Gpi::new(&mut buffer, 19, 9, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_marker(8).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    ps.set_marker_box(5 << 15, 3 << 15).unwrap();
    assert_eq!(ps.marker_box(), (5 << 15, 3 << 15));
    ps.pop_attributes(1).unwrap();
    let default = (7 << 16, 7 << 16);
    assert_eq!(ps.marker_box(), default);

    let mut store = SegmentStore::new();
    let mut short = [0; 22];
    let mut big_endian = [0; 22];
    store.open(1).unwrap();
    assert!(store.set_marker_box(&mut ps, Point::new(5 << 15, 3 << 15)).is_err());
    assert_eq!(store.element_pointer(), 0);
    store.set_marker_box(&mut ps, Point::new(3 << 16, 3 << 16)).unwrap();
    store.marker(&mut ps, Point::new(4, 4)).unwrap();
    store.pop_attributes(&mut ps, 1).unwrap();
    store.marker(&mut ps, Point::new(13, 4)).unwrap();
    store.close().unwrap();
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut short), Ok(short.len()));
    assert_eq!(&short[..8], &[0x77, 6, 3, 0, 3, 0, 0x80, 0]);
    assert_eq!(&short[14..16], &[0x3f, 0]);
    assert_eq!(store.get_data(1, &mut 0, &mut Some(S370Short), &mut big_endian), Ok(big_endian.len()));
    assert_eq!(&big_endian[..8], &[0x77, 6, 0, 3, 0, 3, 0x80, 0]);
    store.open(2).unwrap();
    let mut consumed = 0;
    store.put_data(S370Short, &big_endian, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, big_endian.len());
    store.close().unwrap();

    for id in [1, 2] {
        ps.erase();
        store.draw_segment(id, &mut ps).unwrap();
        assert_eq!(ps.pixels().iter().filter(|&&pixel| pixel != 0).count(), 3 * 3 + 7 * 7);
        assert_eq!(ps.pel_at(Point::new(2, 4)), Ok(Rgb::BLACK));
        assert_eq!(ps.pel_at(Point::new(10, 4)), Ok(Rgb::WHITE));
        assert_eq!(ps.marker_box(), default);
    }

    let zero = [0x37, 6, 0, 0, 5, 0, 0x80, 0, 0xc2, 4, 4, 0, 4, 0];
    ps.erase();
    store.put_data(PcShort, &zero, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.marker_box(), (0, 5 << 16));
    assert_eq!(ps.position(), Point::new(4, 4));
    assert!(ps.pixels().iter().all(|&pixel| pixel == 0));
    let zero_width = [0x37, 4, 0, 0, 5, 0];
    store.open(3).unwrap();
    store.put_data(PcShort, &zero_width, &mut 0, &mut ps).unwrap();
    store.close().unwrap();
    let mut conversion = [0; 6];
    assert_eq!(store.get_data(3, &mut 0, &mut Some(S370Short), &mut conversion), Ok(6));
    assert_eq!(conversion, [0x37, 4, 0, 0, 0, 5]);
    store.draw_segment(3, &mut ps).unwrap();
    assert_eq!(ps.marker_box(), (0, 5 << 16));
    assert!(ps.pop_attributes(1).is_err());
}

#[test]
fn preserved_character_box_keeps_signed_fractions_and_default_state() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcShort, S370Short},
        pmgre::CHAR_BOX_MASK, segments::SegmentStore, AM_PRESERVE,
    };
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let default = ps.char_box().unwrap();
    assert_ne!(default, Point::default());
    let box_size = Point::new(-(1 << 15), (2 << 16) + (1 << 14));
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    let mut store = SegmentStore::new();
    let mut little = [0; 14];
    let mut big = [0; 14];
    store.open(1).unwrap();
    store.set_character_box(&mut ps, box_size).unwrap();
    store.pop_attributes(&mut ps, 1).unwrap();
    store.close().unwrap();
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut little), Ok(little.len()));
    assert_eq!(little, [0x03, 10, 0xff, 0xff, 2, 0, 0, 0x80, 0, 0x40, 0x80, 0, 0x3f, 0]);
    assert_eq!(store.get_data(1, &mut 0, &mut Some(S370Short), &mut big), Ok(big.len()));
    assert_eq!(big, [0x03, 10, 0xff, 0xff, 0, 2, 0x80, 0, 0x40, 0, 0x80, 0, 0x3f, 0]);
    let mut consumed = 0;
    store.put_data(S370Short, &big[..12], &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, 12);
    assert_eq!(ps.char_box(), Ok(box_size));
    store.put_data(S370Short, &big[12..], &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, 2);
    assert_eq!(ps.char_box(), Ok(default));
    let mut bundle = [0; 24];
    assert_eq!(ps.query_attrs(2, CHAR_BOX_MASK, &mut bundle).unwrap() & CHAR_BOX_MASK, CHAR_BOX_MASK);
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.query_attrs(2, CHAR_BOX_MASK, &mut bundle).unwrap() & CHAR_BOX_MASK, CHAR_BOX_MASK);

    let zero = [0x33, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0x80, 0];
    store.put_data(PcShort, &zero, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.char_box(), Ok(Point::default()));
    assert_eq!(ps.query_attrs(2, CHAR_BOX_MASK, &mut bundle).unwrap() & CHAR_BOX_MASK, 0);
    let mut use_default = zero;
    use_default[10] = 0;
    store.put_data(PcShort, &use_default, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.char_box(), Ok(default));
    assert!(ps.pop_attributes(1).is_err());
    ps.set_char_box(box_size.x, box_size.y).unwrap();
    ps.set_attrs(2, CHAR_BOX_MASK, CHAR_BOX_MASK, &[]).unwrap();
    assert_eq!(ps.char_box(), Ok(default));
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.char_box(), Ok(box_size));
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.char_box(), Ok(default));
}

#[test]
fn character_precision_and_direction_round_trip_with_pop() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcLong, S370Short},
        pmgre::{CHAR_DIRECTION_MASK, CHAR_MODE_MASK},
        segments::{DrawMode, SegmentStore},
        AM_PRESERVE, CHDIRN_LEFTRIGHT, CM_MODE1, CM_MODE2, CM_MODE3,
    };
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut store = SegmentStore::new();
    store.set_draw_mode(DrawMode::Retain).unwrap();
    store.open(1).unwrap();
    store.set_character_mode(&mut ps, CM_MODE2).unwrap();
    store.set_character_direction(&mut ps, CHDIRN_LEFTRIGHT).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    store.set_character_mode(&mut ps, i32::MAX).unwrap();
    assert_eq!(store.set_character_direction(&mut ps, 5), Err(GpiError::INVALID_PARAMETER));
    store.set_character_direction(&mut ps, 2).unwrap();
    store.pop_attributes(&mut ps, 2).unwrap();
    store.close().unwrap();
    assert_eq!(ps.char_mode(), CM_MODE1);

    let wire = [0x39, 2, 0x3a, 1, 0x79, 0, 0x7a, 2, 0x3f, 0, 0x3f, 0];
    for format in [PcLong, S370Short] {
        let mut bytes = [0; 12];
        assert_eq!(store.get_data(1, &mut 0, &mut Some(format), &mut bytes), Ok(wire.len()));
        assert_eq!(bytes, wire);
    }

    ps.set_attr_mode(0).unwrap();
    let mut consumed = 0;
    store.put_data(S370Short, &wire[..8], &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, 8);
    assert_eq!(ps.char_direction(), 2);
    assert_eq!(ps.char_mode(), CM_MODE1);
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.char_direction(), CHDIRN_LEFTRIGHT);
    assert_eq!(ps.char_mode(), CM_MODE1);
    store.put_data(S370Short, &wire[10..], &mut consumed, &mut ps).unwrap();
    assert_eq!(ps.char_mode(), CM_MODE2);
    assert!(ps.pop_attributes(1).is_err());
    for invalid in &[[0x39, 4], [0x7a, 5]] {
        assert!(store.put_data(PcLong, invalid, &mut consumed, &mut ps).is_err());
        assert_eq!(ps.char_mode(), CM_MODE2);
    }

    ps.set_attr_mode(AM_PRESERVE).unwrap();
    let mut bundle = [0; 42];
    bundle[14] = CM_MODE3 as u8;
    bundle[40] = 4;
    ps.set_attrs(2, CHAR_MODE_MASK | CHAR_DIRECTION_MASK, 0, &bundle).unwrap();
    assert_eq!(ps.char_mode(), CM_MODE3);
    assert_eq!(ps.char_direction(), 4);
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.char_mode(), CM_MODE2);
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.char_direction(), CHDIRN_LEFTRIGHT);
    assert!(ps.pop_attributes(1).is_err());
}

#[test]
fn transformed_pattern_origin_is_shared_by_region_and_pattern_blit() {
    use dcpu32_gpi::{bitmap::Compression, region::Region, transform::MatrixMode};
    let mut buffer = [1; 32];
    let mut ps = Gpi::new(&mut buffer, 8, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_background(-1).unwrap();
    ps.set_pattern_ref_point(Point::new(-2, 1)).unwrap();
    ps.set_model_transform(&[1 << 16, 0, 0, 0, 1 << 16, 0, 3, 0], MatrixMode::Replace)
        .unwrap();
    ps.set_pattern(9).unwrap();
    ps.set_back_mix(2);
    ps.save().unwrap();
    ps.set_pattern(15).unwrap();
    ps.set_back_mix(5);
    ps.set_pattern_ref_point(Point::default()).unwrap();
    ps.restore(-1).unwrap();
    let lower = Region::from_rects(&[Rect::new(0, 0, 8, 2)]).unwrap();
    ps.paint_region(&lower).unwrap();
    ps.bit_blt(
        None,
        &[Point::new(0, 2), Point::new(8, 4)],
        0xf0,
        Compression::Ignore,
    )
    .unwrap();
    for row in ps.pixels().chunks_exact(8) {
        assert_eq!(row, &[0, 1, 0, 0, 0, 1, 0, 0]);
    }
    ps.set_pattern(64).unwrap();
    ps.set_background(-2).unwrap();
    ps.set_back_mix(4);
    ps.paint_region(&lower).unwrap();
    assert_eq!(&ps.pixels()[16..24], &[1, 0, 1, 1, 1, 0, 1, 1]);
    ps.set_back_mix(0);
    ps.paint_region(&lower).unwrap();
    assert_eq!(&ps.pixels()[16..24], &[1, 0, 1, 1, 1, 0, 1, 1]);
    ps.set_pattern(250).unwrap();
    assert_eq!(ps.pattern(), 0);
}

#[test]
fn tagged_bitmaps_share_ids_and_keep_their_colors_across_repetition() {
    use dcpu32_gpi::{
        bitmap::{Bitmap, BitmapInfo, Compression},
        logical_font::{FontAttrs, SetId},
    };
    let info = BitmapInfo {
        width: 2,
        height: 2,
        bits: 24,
    };
    let bytes = [0, 0, 255, 0, 255, 0, 0, 0, 255, 0, 0, 255, 255, 255, 0, 0];
    assert!(Bitmap::new(info, &[], &bytes[..15]).is_err());
    let tile = Bitmap::new(info, &[], &bytes).unwrap();
    let palette = [
        Rgb::BLACK,
        Rgb::WHITE,
        Rgb::new(255, 0, 0),
        Rgb::new(0, 255, 0),
        Rgb::new(0, 0, 255),
    ];
    let mut buffer = [0; 16];
    let mut ps = Gpi::new(&mut buffer, 4, 4, &palette).unwrap();
    ps.set_bitmap_id(254, &tile).unwrap();
    let handle = ps.query_bitmap_handle(254).unwrap();
    assert_eq!(handle.dimension(), (0, 0));
    handle.set_dimension(305, 197);
    assert_eq!(handle.parameters(), info);
    let mut formats = [-1; 10];
    ps.query_device_bitmap_formats(&mut formats).unwrap();
    assert_eq!(formats, [1, 4, 1, 8, 1, 1, 1, 24, 0, 0]);
    assert!(ps.query_device_bitmap_formats(&mut formats[..3]).is_err());
    assert_eq!(&formats[..3], &[1, 4, 1]);
    assert!(ps.set_char_set(254).is_err());
    assert!(ps.set_marker_set(254).is_err());
    assert!(ps
        .create_log_font(254, None, &FontAttrs::default())
        .is_err());
    let mut ids = [SetId {
        id: 0,
        kind: 0,
        name: [1; 8],
    }];
    ps.query_set_ids(&mut ids).unwrap();
    assert_eq!((ids[0].id, ids[0].kind, ids[0].name), (254, 7, [0; 8]));
    assert!(core::ptr::eq(ps.query_bitmap_handle(254).unwrap(), &tile));
    ps.set_pattern_set(254).unwrap();
    ps.set_pattern(64).unwrap();
    ps.bit_blt(
        None,
        &[Point::new(0, 0), Point::new(4, 4)],
        0xf0,
        Compression::Ignore,
    )
    .unwrap();
    assert_eq!(
        ps.pixels(),
        &[4, 1, 4, 1, 2, 3, 2, 3, 4, 1, 4, 1, 2, 3, 2, 3]
    );
    assert!(ps.delete_set_id(254).is_err());
    ps.set_pattern_set(0).unwrap();
    ps.delete_set_id(254).unwrap();
    assert!(ps.query_bitmap_handle(254).is_err());
    assert_eq!(tile.dimension(), (305, 197));
    ps.set_bitmap_id(1, &tile).unwrap();
    assert!(core::ptr::eq(ps.query_bitmap_handle(1).unwrap(), &tile));
}

#[test]
fn raster_boundaries_use_the_target_space_and_ignore_surface_clipping() {
    use dcpu32_gpi::{
        bitmap::Compression, segments::SegmentStore, transform::MatrixMode,
        GpiError, DCTL_BOUNDARY, DCTL_DISPLAY,
    };
    let segments = SegmentStore::new();
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_draw_control(&segments, DCTL_BOUNDARY, 1).unwrap();
    ps.set_draw_control(&segments, DCTL_DISPLAY, 0).unwrap();
    let one = 1 << 16;
    ps.set_default_view(&[0, one, 0, -one, 0, 0, 45, 5], MatrixMode::Replace).unwrap();
    let dest = [Point::new(10, 20), Point::new(30, 28)];
    ps.bit_blt(None, &dest, 0xff, Compression::Ignore).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(15, 16, 22, 35)));

    ps.reset_boundary_data().unwrap();
    ps.bit_blt(None, &dest, 0xaa, Compression::Ignore).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(15, 16, 22, 35)));

    ps.reset_boundary_data().unwrap();
    ps.set_model_transform(&[0, one, 0, -one, 0, 0, 5, 7], MatrixMode::Replace).unwrap();
    let world = [Point::new(2, 1), Point::new(6, 4), Point::default(), Point::default()];
    ps.wc_bit_blt(None, &world, 0xff, Compression::Ignore).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(7, 8, 10, 10)));

    ps.reset_boundary_data().unwrap();
    ps.set_model_transform(&[], MatrixMode::Replace).unwrap();
    let origin = Point::new(10, 20);
    ps.set_position(origin).unwrap();
    for data in [[0x40, 0x00], [0, 0]] {
        ps.reset_boundary_data().unwrap();
        ps.image(0, 3, 2, &data).unwrap();
        assert_eq!(ps.query_boundary_data(), Ok(Rect::new(9, 18, 10, 20)));
        assert_eq!(ps.position(), origin);
    }

    ps.reset_boundary_data().unwrap();
    ps.set_model_transform(&[2 * one, 0, 0, 0, one, 0, 3, 5], MatrixMode::Replace).unwrap();
    ps.image(0, 3, 2, &[0x40, 0]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(22, 23, 23, 25)));

    ps.reset_boundary_data().unwrap();
    let empty = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    ps.set_default_view(&[one, 0, 0, 0, 0], MatrixMode::Replace).unwrap();
    assert_eq!(ps.bit_blt(None, &dest, 0xff, Compression::Ignore), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.image(0, 3, 2, &[0x40, 0]), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.query_boundary_data(), Ok(empty));
    ps.set_draw_control(&segments, DCTL_BOUNDARY, 0).unwrap();
    ps.bit_blt(None, &dest, 0xff, Compression::Ignore).unwrap();
    ps.image(0, 3, 2, &[0x40, 0]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(empty));
    assert_eq!(ps.pixels(), &[0; 9]);
}

#[test]
fn image_keeps_position_and_clips_packed_rows_without_realigning_bits() {
    let mut buffer = [1; 30];
    let mut ps = Gpi::new(&mut buffer, 10, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_position(Point::new(-1, 2)).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_background(-1).unwrap();
    ps.set_back_mix(2);
    ps.set_clip(Rect::new(1, 1, 9, 3)).unwrap();
    let data = [0x30, 0xff, 0x48, 0x3f]; // ten useful bits per row
    for (format, width, height, bytes) in [
        (0, 10, 2, &data[..3]),
        (0, 10, 1, &data[..]),
        (1, 10, 2, &data[..]),
        (0, 2041, 1, &data[..]),
    ] {
        assert!(ps.image(format, width, height, bytes).is_err());
    }
    assert_eq!(ps.pixels(), &[1; 30]);
    ps.image(0, 10, 2, &data).unwrap();
    assert_eq!(ps.position(), Point::new(-1, 2));
    assert_eq!(&ps.pixels()[..10], &[1, 1, 1, 0, 0, 0, 0, 1, 1, 1]);
    assert_eq!(&ps.pixels()[10..20], &[1, 0, 0, 1, 0, 0, 0, 0, 0, 1]);
    assert_eq!(&ps.pixels()[20..], &[1; 10]);
}

#[test]
fn bit_image_tiles_keep_packed_offsets_and_distinct_mix_modes() {
    const WIDTH: usize = 271;
    const HEIGHT: usize = 73;
    const SOURCE_WIDTH: usize = 277;
    const SOURCE_HEIGHT: usize = 79;
    const STRIDE: usize = SOURCE_WIDTH.div_ceil(8);
    let data: Vec<u8> = (0..STRIDE * SOURCE_HEIGHT).map(|i| (i * 43 + i / STRIDE * 17) as u8).collect();
    let mut buffer: Vec<u8> = (0..WIDTH * HEIGHT).map(|i| (i % 3 == 0) as u8).collect();
    let original = buffer.clone();
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut ps = Gpi::new(&mut buffer, WIDTH as u32, HEIGHT as u32, &palette).unwrap();
    let position = Point::new(-3, 75);
    ps.set_position(position).unwrap();
    ps.set_clip(Rect::new(1, 2, 270, 72)).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_background(-1).unwrap();
    ps.set_mix(MixMode::Xor).unwrap();
    ps.set_back_mix(2);
    ps.image(0, SOURCE_WIDTH as i32, SOURCE_HEIGHT as i32, &data).unwrap();
    assert_eq!(ps.position(), position);
    for (index, &actual) in ps.pixels().iter().enumerate() {
        let x = index % WIDTH;
        let y = HEIGHT - 1 - index / WIDTH;
        let expected = if (1..270).contains(&x) && (2..72).contains(&y) {
            let col = x + 3;
            let row = 75 - y;
            if data[row * STRIDE + col / 8] >> (7 - col % 8) & 1 == 0 { 0 } else { original[index] ^ 1 }
        } else {
            original[index]
        };
        assert_eq!(actual, expected, "pixel ({x}, {y})");
    }
}

#[test]
fn metafile_replays_os2_499_gpiimage_rows() {
    use dcpu32_gpi::metafile::Metafile;

    let mut bytes = *include_bytes!("fixtures/os2-499-gpiimage.met");
    let mut replay_pixels = vec![0; 64 * 64];
    let mut direct_pixels = replay_pixels.clone();
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut replay = Gpi::new(&mut replay_pixels, 64, 64, &colors).unwrap();
    let mut direct = Gpi::new(&mut direct_pixels, 64, 64, &colors).unwrap();
    direct.set_position(Point::new(10, 49)).unwrap();
    direct.image(0, 12, 3, &[0xc0, 0x10, 0x24, 0x20, 0xff, 0xf0]).unwrap();
    direct.set_position(Point::new(30, 49)).unwrap();
    direct.image(0, 2040, 2, &[0x5a; 510]).unwrap();
    let mut met = Metafile::load(&mut bytes).unwrap();
    let mut scratch = vec![0; 1269];
    met.play(&mut replay, &mut scratch).unwrap();
    assert!(replay.pixels().iter().any(|&pixel| pixel != 0));
    assert_eq!(replay.pixels(), direct.pixels());

    let last_rows = met.bytes().windows(8)
        .position(|bytes| bytes == [0x91, 6, 0, 0, 7, 0xf8, 0, 2]).unwrap();
    met.set_bits(last_rows + 7, &[3]).unwrap();
    let mut pixels = [0; 64 * 64];
    let mut target = Gpi::new(&mut pixels, 64, 64, &colors).unwrap();
    assert_eq!(met.play(&mut target, &mut scratch), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(target.pixels(), &[0; 64 * 64]);
}

#[test]
fn metafile_gpiimage_at_given_position_moves_the_pen() {
    use dcpu32_gpi::metafile::Metafile;

    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, &[]);
    append_met_field(&mut bytes, 0xa8bb, &[]);
    append_met_field(&mut bytes, 0xeebb, &[
        0xd1, 14, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 3, 0, 1,
        0x92, 1, 0xa0, 0x93, 0,
    ]);
    append_met_field(&mut bytes, 0xa9bb, &[]);
    append_met_field(&mut bytes, 0xa9a8, &[]);
    let met = Metafile::load(&mut bytes).unwrap();
    let mut pixels = [0; 8];
    let mut ps = Gpi::new(&mut pixels, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    met.play(&mut ps, &mut [0; 24]).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 0, 1, 0, 0, 0, 0]);
    assert_eq!(ps.position(), Point::new(1, 1));
}

#[test]
fn metafile_records_gpiimage_rows_in_one_field_and_recovers_from_a_full_buffer() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS};

    let mut buffer = vec![0; 34_000];
    let dc = NativeDc::default();
    let mut slot = None;
    let mut device = NativeDevice::unopened(&dc, &mut slot).unwrap();
    let size = Point::new(12, 4);
    device.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut buffer), size, colors: &[] }).unwrap();
    let ps = device.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_position(Point::new(0, 3)).unwrap();
    assert_eq!(ps.image(0, 2040, 140, &vec![0xff; 255 * 140]), Err(GpiError::CAPACITY));
    ps.image(0, 12, 2, &[0xc0, 0x10, 0x24, 0x20]).unwrap();
    device.destroy(None).unwrap();
    device.close().unwrap();
    let met = device.close_metafile().unwrap();
    let image = [0xd2, 4, 0, 0, 0, 0, 0x91, 6, 0, 0, 0, 12, 0, 2,
        0x92, 2, 0xc0, 0x10, 0x92, 2, 0x24, 0x20, 0x93, 0, 0x49, 0];
    assert!(met.bytes().windows(image.len()).any(|bytes| bytes == image));
    let mut pixels = [0; 48];
    let mut replay = Gpi::new(&mut pixels, 12, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    met.play(&mut replay, &mut [0; 384]).unwrap();
    assert_eq!(replay.pel_at(Point::new(0, 3)), Ok(Rgb::WHITE));
    assert_eq!(replay.pel_at(Point::new(0, 2)), Ok(Rgb::BLACK));
}

#[test]
fn bitblt_maps_monochrome_through_the_two_presentation_spaces() {
    use dcpu32_gpi::bitmap::Compression;
    let red = Rgb::new(255, 0, 0);
    let blue = Rgb::new(0, 0, 255);
    let colors = [Rgb::BLACK, Rgb::WHITE, red, blue];
    let mono = [Rgb::BLACK, Rgb::WHITE];
    let mut mono_pixels = [1, 0];
    let mut color_pixels = [0; 2];
    let mut bits = Gpi::new(&mut mono_pixels, 2, 1, &mono).unwrap();
    let mut color = Gpi::new(&mut color_pixels, 2, 1, &colors).unwrap();
    color.set_rgb_mode(true);
    color.set_foreground(red.to_u32() as i32).unwrap();
    color.set_background(blue.to_u32() as i32).unwrap();
    let bounds = [Point::default(), Point::new(2, 1), Point::default()];
    color
        .bit_blt(Some(&bits), &bounds, 0xcc, Compression::Ignore)
        .unwrap();
    assert_eq!(color.pixels(), &[2, 3]);
    bits.set_foreground(-1).unwrap();
    bits.set_background(-2).unwrap();
    bits.bit_blt(Some(&color), &bounds, 0xcc, Compression::Ignore)
        .unwrap();
    assert_eq!(bits.pixels(), &[0, 1]);
}

#[test]
fn segment_attributes_control_chain_membership_and_transformed_replay() {
    use dcpu32_gpi::segments::{Element, SegmentAttr as A, SegmentStore};
    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};
    let mut store = SegmentStore::new();
    assert!(store.initial_segment_attr(A::Dynamic));
    assert!(!store.initial_segment_attr(A::Detectable));
    store.set_initial_segment_attr(A::Dynamic, false);
    store.set_initial_segment_attr(A::Chained, false);
    store.open(3).unwrap();
    store.record(Element::Pel(Point::new(1, 0))).unwrap();
    store.close().unwrap();
    store.set_initial_segment_attr(A::Chained, true);
    store.open(4).unwrap();
    store.record(Element::Pel(Point::default())).unwrap();
    store.close().unwrap();
    assert!(!store.segment_attr(3, A::Chained).unwrap());
    assert_eq!(store.segment_transform(3), Ok(MatrixLf::IDENTITY));
    store
        .set_segment_transform(3, &[1 << 16, 0, 0, 0, 1 << 16, 0, 1], MatrixMode::Replace)
        .unwrap();
    let mut pixels = [0; 4];
    let mut ps = Gpi::new(&mut pixels, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    store.draw_chain(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 0, 0]);
    store.draw_segment(3, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 1, 0]);
    assert_eq!(ps.mix(), MixMode::Overwrite);
    assert!(store.set_priority(3, 4, true).is_err());
    store.set_segment_attr(3, A::Chained, true).unwrap();
    assert_eq!(store.query_priority(4, true), Ok(Some(3)));
    store.set_segment_attr(4, A::Visible, false).unwrap();
    store.draw_chain(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 1, 0]);
    store.set_segment_attr(3, A::Chained, false).unwrap();
    store.delete_segment(3).unwrap();
    assert_eq!(store.query_priority(4, true), Ok(None));
    assert!(store.set_priority(4, 4, false).is_err());
}

#[test]
fn segment_instance_transforms_the_origin_and_restores_the_callers_pen() {
    use dcpu32_gpi::{
        segments::{Element, SegmentAttr, SegmentStore},
        transform::MatrixMode,
    };
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Chained, false);
    store.open(5).unwrap();
    store.record(Element::Line(Point::new(1, 0))).unwrap();
    store.close().unwrap();
    let mut pixels = [0; 12];
    let mut ps = Gpi::new(&mut pixels, 12, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_model_transform(&[2 << 16, 0, 0, 0, 1 << 16], MatrixMode::Replace)
        .unwrap();
    let old_model = ps.model_transform();
    let caller = Point::new(4, 0);
    let translate = [1 << 16, 0, 0, 0, 1 << 16, 0, 3];
    for (mode, first, count) in [
        (MatrixMode::Add, 3, 2),
        (MatrixMode::Preempt, 6, 2),
        (MatrixMode::Replace, 3, 1),
    ] {
        ps.erase();
        ps.set_position(caller).unwrap();
        store
            .call_segment_matrix(5, &translate, mode, &mut ps)
            .unwrap();
        for (x, &v) in ps.pixels().iter().enumerate() {
            assert_eq!(v != 0, (first..=first + count).contains(&x));
        }
        assert_eq!(ps.model_transform(), old_model);
        assert_eq!(ps.position(), caller);
    }
    store.open(6).unwrap();
    store.record(Element::Color(i32::MIN)).unwrap();
    assert!(store
        .call_segment_matrix(6, &translate, MatrixMode::Replace, &mut ps)
        .is_err());
    store.close().unwrap();
    assert!(store
        .call_segment_matrix(6, &translate, MatrixMode::Replace, &mut ps)
        .is_err());
    assert_eq!(ps.model_transform(), old_model);
    assert_eq!(ps.position(), caller);
    assert_eq!(ps.mix(), MixMode::Overwrite);
}

#[test]
fn segment_call_restarts_the_callers_line_phase_and_join() {
    use dcpu32_gpi::{segments::{Element, SegmentAttr, SegmentStore}, transform::MatrixMode, LineStyle};
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Chained, false);
    store.open(1).unwrap();
    store.record(Element::Tag(57)).unwrap();
    store.close().unwrap();
    let mut pixels = [0; 17];
    let mut ps = Gpi::new(&mut pixels, 17, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_line_style(LineStyle::Dashed { on: 4, off: 4 }).unwrap();
    ps.set_mix(MixMode::Invert).unwrap();
    ps.set_position(Point::new(1, 0)).unwrap();
    ps.line(Point::new(4, 0)).unwrap();
    store.call_segment_matrix(1, &[], MatrixMode::Replace, &mut ps).unwrap();
    assert_eq!(ps.position(), Point::new(4, 0));
    ps.line(Point::new(16, 0)).unwrap();
    assert!(ps.pixels()[1..].iter().zip(b"1110111000011110").all(|(pel, bit)| *pel == bit - b'0'));
}

#[test]
fn native_viewing_matrix_is_captured_by_each_new_segment() {
    use dcpu32_gpi::segments::{DrawMode, SegmentAttr, SegmentChange, SegmentStore};
    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};

    let mut surface = [0; 40 * 16];
    let mut ps = Gpi::new(&mut surface, 40, 16, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut segments = SegmentStore::new();
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    segments.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).unwrap();

    let mut view = MatrixLf::IDENTITY.0;
    view[6] = 10;
    assert!(ps.set_segment_viewing_transform(&view, MatrixMode::Add).is_err());
    ps.set_segment_viewing_transform(&view, MatrixMode::Replace).unwrap();
    let point = Point::new(11, 9);
    assert_eq!(ps.to_device(point), Ok(point));
    ps.set_position(Point::new(10, 9)).unwrap();
    ps.line(Point::new(13, 9)).unwrap();
    assert_eq!(ps.pel_at(point), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(Point::new(21, 9)), Ok(Rgb::BLACK));

    ps.change_segment(&mut segments, SegmentChange::Open(1)).unwrap();
    assert!(ps.set_segment_viewing_transform(&[], MatrixMode::Replace).is_err());
    segments.set_tag(&mut ps, 57).unwrap();
    segments.move_to(&mut ps, Point::new(10, 11)).unwrap();
    segments.line_to(&mut ps, Point::new(13, 11)).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Close).unwrap();
    assert_eq!(ps.pel_at(Point::new(21, 11)), Ok(Rgb::WHITE));

    view[6] = 20;
    ps.set_segment_viewing_transform(&view, MatrixMode::Replace).unwrap();
    ps.erase();
    segments.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pel_at(Point::new(21, 11)), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(Point::new(31, 11)), Ok(Rgb::BLACK));
    let mut hits = [[0; 2]];
    assert_eq!(segments.correlate_segment(1, 1, Point::new(21, 11), 1, 1, &mut hits, &mut ps), Ok(1));
    assert_eq!(hits, [[1, 57]]);
    assert_eq!(ps.to_device(point), Ok(point));

    ps.change_segment(&mut segments, SegmentChange::Open(2)).unwrap();
    segments.move_to(&mut ps, Point::new(10, 13)).unwrap();
    segments.line_to(&mut ps, Point::new(13, 13)).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Close).unwrap();
    assert_eq!(ps.pel_at(Point::new(31, 13)), Ok(Rgb::WHITE));
    assert_eq!(ps.segment_viewing_transform(), Ok(MatrixLf(view)));

    segments.set_segment_attr(1, SegmentAttr::Chained, false).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Open(3)).unwrap();
    segments.record_segment_call(1, &[], MatrixMode::Replace, &mut ps).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Close).unwrap();
    ps.erase();
    segments.draw_segment(3, &mut ps).unwrap();
    assert_eq!(ps.pel_at(Point::new(21, 11)), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(Point::new(31, 11)), Ok(Rgb::BLACK));

    segments.set_draw_mode(DrawMode::Draw).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Open(4)).unwrap();
    assert_eq!(ps.open_segment_draw_mode(), Some(DrawMode::Draw));
    let saved = ps.save().unwrap();
    ps.change_segment(&mut segments, SegmentChange::Close).unwrap();
    ps.restore(saved).unwrap();
    assert_eq!(ps.open_segment_draw_mode(), None);
    assert_eq!(ps.to_device(point), Ok(Point::new(31, 9)));
    ps.set_segment_viewing_transform(&[], MatrixMode::Replace).unwrap();
}

#[test]
fn retained_segment_call_resolves_target_and_restores_parent_matrix() {
    use dcpu32_gpi::{segments::{Element, SegmentAttr, SegmentStore}, transform::{MatrixLf, MatrixMode}};
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    let mut pixels = [0; 12];
    let mut ps = Gpi::new(&mut pixels, 12, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    store.open(1).unwrap();
    store.record(Element::Pel(Point::new(1, 0))).unwrap();
    store.close().unwrap();
    store.open(2).unwrap();
    let mut instance = MatrixLf::IDENTITY.0;
    instance[6] = 3;
    store.record_segment_call(1, &instance, MatrixMode::Add, &mut ps).unwrap();
    store.record(Element::Pel(Point::new(2, 0))).unwrap();
    store.close().unwrap();
    instance[6] = 2;
    store.set_segment_transform(2, &instance, MatrixMode::Replace).unwrap();
    assert_eq!(ps.pixels(), &[0; 12]);
    assert_eq!(store.draw_segment(2, &mut ps), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.pixels(), &[0; 12]);
    assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);
    store.set_segment_attr(1, SegmentAttr::Chained, false).unwrap();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0]);
    assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);

    let hit = Point::new(1, 0);
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).unwrap();
    ps.set_pick_aperture_position(hit).unwrap();
    ps.set_draw_control(&store, dcpu32_gpi::DCTL_DISPLAY, 0).unwrap();
    ps.set_draw_control(&store, dcpu32_gpi::DCTL_CORRELATE, 1).unwrap();
    ps.set_tag(57).unwrap();
    assert_eq!(ps.draw_status(|ps| ps.set_pel_at(hit)), Ok(2));
    ps.set_tag(58).unwrap();
    assert_eq!(store.record_segment_call_status(1, &[], MatrixMode::Add, &mut ps), Ok(2));
    assert_eq!(ps.query_pick_count(), Ok(1));
    let tag = ps.query_pick_data(1).unwrap().tag;
    assert_eq!(tag, 57);
    assert_eq!(ps.pixels(), &[0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0]);
    ps.set_draw_control(&store, dcpu32_gpi::DCTL_CORRELATE, 0).unwrap();
    ps.set_draw_control(&store, dcpu32_gpi::DCTL_DISPLAY, 1).unwrap();

    store.open(1).unwrap();
    assert_eq!(
        store.record_segment_call(2, &[], MatrixMode::Add, &mut ps),
        Err(GpiError::INVALID_PARAMETER)
    );
    assert_eq!(store.element_pointer(), 0);
    assert_eq!(store.element_count(1), Ok(1));
    store.close().unwrap();

    store.delete_segment(1).unwrap();
    assert_eq!(store.draw_segment(2, &mut ps), Err(GpiError::INVALID_HANDLE));
    assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);
    store.open(1).unwrap();
    store.record(Element::Pel(Point::new(3, 0))).unwrap();
    store.close().unwrap();
    store.set_segment_attr(1, SegmentAttr::Chained, false).unwrap();
    ps.erase();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    store.set_segment_attr(1, SegmentAttr::Visible, false).unwrap();
    ps.erase();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pixels()[8], 1);
    store.set_segment_attr(2, SegmentAttr::PropVisible, false).unwrap();
    ps.erase();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pixels()[8], 0);
    assert_eq!(ps.pixels()[4], 1);
}

#[test]
fn application_element_stays_one_editable_item_and_exposes_original_orders() {
    use dcpu32_gpi::segments::{DrawMode, Element, GraphicsElement, SegmentAttr, SegmentStore};
    let order = GraphicsElement {
        kind: 1234,
        description: b"stroke\0unused",
        orders: &[0x21, 4, 1, 0, 1, 0, 0xa1, 2, 2, 0],
        wide_coordinates: false,
    };
    let invalid = GraphicsElement {
        orders: &[0xa1, 1, 2],
        ..order
    };
    let mut store = SegmentStore::new();
    let mut pixels = [0; 8];
    let mut ps = Gpi::new(&mut pixels, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.set_initial_segment_attr(SegmentAttr::Chained, false);
    store.set_draw_mode(DrawMode::Draw).unwrap();
    store.open(1).unwrap();
    store.element(&order, &mut ps).unwrap();
    assert!(store.query_element().is_err());
    assert_eq!(ps.pixels(), &[0; 8]);
    store.close().unwrap();
    assert_eq!(store.element_count(1), Ok(1));
    store.set_draw_mode(DrawMode::Retain).unwrap();
    store.open(1).unwrap();
    store.set_element_pointer(1).unwrap();
    let mut desc = [0xff; 4];
    assert_eq!(store.query_element_type(&mut desc), Ok((1234, 10)));
    assert_eq!(&desc, b"str\0");
    let mut tail = [0xee; 6];
    assert_eq!(store.query_element_bytes(7, &mut tail), Ok(3));
    assert_eq!(tail, [2, 2, 0, 0xee, 0xee, 0xee]);
    assert!(store.query_element_bytes(11, &mut tail).is_err());
    assert!(store.element(&invalid, &mut ps).is_err());
    assert_eq!(store.element_count(1), Ok(1));
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 1, 1, 0, 0, 0, 0]);
    store.open(1).unwrap();
    store.set_element_pointer(1).unwrap();
    assert_eq!(store.delete_element(), Ok(Element::Orders(&order)));
    store.close().unwrap();
    ps.erase();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0; 8]);
    store.element(&order, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 1, 1, 0, 0, 0, 0]);
}

#[test]
fn failed_relative_element_never_commits_a_replacement() {
    use dcpu32_gpi::segments::{
        DrawMode, EditMode, Element, GraphicsElement, SegmentAttr, SegmentStore,
    };
    let relative = GraphicsElement {
        kind: -7,
        description: b"",
        orders: &[0xa1, 2, 1, 0],
        wide_coordinates: true,
    };
    let mut store = SegmentStore::new();
    let mut pixels = [0; 2];
    let mut ps = Gpi::new(&mut pixels, 2, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
    store.open(1).unwrap();
    store.record(Element::Label(11)).unwrap();
    store.set_edit_mode(EditMode::Replace).unwrap();
    ps.set_position(Point::new(i32::MAX, 0)).unwrap();
    assert!(store.element(&relative, &mut ps).is_err());
    store.close().unwrap();
    store.set_draw_mode(DrawMode::Retain).unwrap();
    store.open(1).unwrap();
    store.set_element_pointer(1).unwrap();
    assert_eq!(store.query_element(), Ok(Element::Label(11)));
    store.element(&relative, &mut ps).unwrap(); // Retention does not execute the delta.
    store.close().unwrap();
    ps.set_position(Point::default()).unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 1]);
}

#[test]
fn logical_color_table_preserves_sparse_entries_and_reports_physical_matches() {
    use dcpu32_gpi::color::{ColorFormat, INDEX, QLCT_RGB, REALIZED, RESET};
    let device = [Rgb::BLACK, Rgb::new(0x20, 0x80, 0xc0), Rgb::WHITE];
    let mut pixels = [0; 2];
    let mut ps = Gpi::new(&mut pixels, 2, 1, &device).unwrap();
    let mut data = [-1; 3];
    ps.query_color_data(&mut data).unwrap();
    assert_eq!(data, [0, 0, 15]);
    ps.create_log_color_table(0, ColorFormat::Indexed, -1, &[20, 0x2080c0, 22, 0x2081c0])
        .unwrap();
    assert!(ps
        .create_log_color_table(0, ColorFormat::Indexed, 0, &[20, 0, 256, 1])
        .is_err());
    ps.query_color_data(&mut data).unwrap();
    assert_eq!(data, [1, 0, 22]);
    let mut entries = [-9; 6];
    assert_eq!(ps.query_log_color_table(0, 20, &mut entries), Ok(3));
    assert_eq!(entries, [0x2080c0, -1, 0x2081c0, -9, -9, -9]);
    assert_eq!(ps.query_log_color_table(INDEX, 20, &mut entries), Ok(4));
    assert_eq!(&entries[..4], &[20, 0x2080c0, 22, 0x2081c0]);
    assert!(ps.query_rgb_color(0, 21).is_err());
    assert_eq!(ps.query_rgb_color(REALIZED, 22), Ok(device[1]));
    assert_eq!(ps.query_color_index(0, 0x2081c0), Ok(20));
    assert_eq!(
        ps.query_real_colors(INDEX | REALIZED, 1, &mut entries),
        Ok(4)
    );
    assert_eq!(&entries[..4], &[20, 0x2080c0, 7, 0xffffff]);
    ps.set_foreground(22).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    assert_eq!(ps.query_pel(Point::default()), Ok(20));
    assert!(ps.query_pel(Point::new(-1, 0)).is_err());
    ps.save().unwrap();
    ps.create_log_color_table(0, ColorFormat::Rgb, 0, &[])
        .unwrap();
    assert_eq!(ps.query_log_color_table(INDEX, 0, &mut []), Ok(QLCT_RGB));
    assert_eq!(ps.query_color_index(0, 0x2081c0), Ok(0x2080c0));
    assert_eq!(ps.query_pel(Point::default()), Ok(0x2080c0));
    ps.restore(-1).unwrap();
    assert_eq!(ps.foreground(), 22);
    ps.create_log_color_table(RESET, ColorFormat::Consecutive, 16, &[0x2080c0])
        .unwrap();
    assert_eq!(ps.query_log_color_table(0, 22, &mut entries), Ok(0));
    assert_eq!(ps.logical_color(22).rgb, Rgb::BLACK);
    assert_eq!(ps.pixels(), &[1, 0]);
}

#[test]
fn wc_bit_blt_scales_only_target_and_ignores_rotation() {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo, Compression};
    use dcpu32_gpi::transform::MatrixMode;
    let bits = [0x40, 0, 0, 0];
    let bitmap = Bitmap::new(
        BitmapInfo {
            width: 3,
            height: 1,
            bits: 1,
        },
        &[],
        &bits,
    )
    .unwrap();
    let mut buffer = [0; 18];
    let mut ps = Gpi::new(&mut buffer, 6, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_background(-1).unwrap();
    let one = 1 << 16;
    ps.set_model_transform(&[0, 2 * one, 0, -one, 0, 0, 1, 1], MatrixMode::Replace)
        .unwrap();
    ps.wc_bit_blt(
        Some(&bitmap),
        &[
            Point::default(),
            Point::new(2, 1),
            Point::new(1, 0),
            Point::new(3, 1),
        ],
        0xcc,
        Compression::Ignore,
    )
    .unwrap();
    assert_eq!(
        ps.pixels(),
        &[0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
}

#[test]
fn comment_roundtrips_binary_payload_and_rejects_oversize_atomically() {
    use dcpu32_gpi::{metafile::Recorder, segments::SegmentStore};
    let mut store = SegmentStore::new();
    let mut data = [0; 255];
    data[254] = 0xfe;
    store.open(1).unwrap();
    store.comment(&data).unwrap();
    assert!(store.comment(&[0; 256]).is_err());
    assert_eq!(store.element_count(1), Ok(1));
    let mut out = [0; 257];
    assert_eq!(store.query_element_bytes(0, &mut out), Ok(257));
    assert_eq!(&out[..2], &[1, 255]);
    assert_eq!(&out[2..], &data);
    assert_eq!(store.query_element_bytes(256, &mut out[..2]), Ok(1));
    assert_eq!(out[0], 0xfe);
    let mut bytes = [0; 400];
    let mut rec = Recorder::begin(&mut bytes).unwrap();
    assert!(rec.comment(&[0; 256]).is_err());
    rec.comment(&data).unwrap();
    rec.comment(&[]).unwrap();
    rec.move_to(Point::new(1, 1)).unwrap();
    let met = rec.finish().unwrap();
    let mut pixels = [0; 4];
    let mut ps = Gpi::new(&mut pixels, 2, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    met.play(&mut ps, &mut [0; 300]).unwrap();
    assert_eq!(ps.position(), Point::new(1, 1));
    assert_eq!(ps.pixels(), &[0; 4]);
}

#[test]
fn gre_entry4_resolves_pel_operations_by_original_ordinal_and_selector() {
    use dcpu32_gpi::pmgre::resolve_entry4;
    assert!(resolve_entry4(13).is_none());
    let entry = resolve_entry4(14).unwrap();
    let mut buffer = [0; 4];
    let mut ps = Gpi::new(&mut buffer, 2, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let p = Point::new(1, 0);
    ps.set_foreground(-2).unwrap();
    assert_eq!(entry(&mut ps, p, 0, 0x4028), Ok(1));
    let white = ps.query_color_index(0, 0xffffff).unwrap();
    assert_eq!(entry(&mut ps, p, 0, 0x4027), Ok(white));
    ps.set_mix(MixMode::Xor).unwrap();
    assert_eq!(
        entry(&mut ps, p, 1, 0x4028),
        Err(GpiError::INVALID_PARAMETER)
    );
    assert_eq!(entry(&mut ps, p, 0, 0xffff), Err(GpiError::UNSUPPORTED));
    assert_eq!(ps.pixels(), &[0, 0, 0, 1]);
    ps.set_pel_at(p).unwrap();
    assert_eq!(ps.pixels(), &[0; 4]);
}

#[test]
fn gre_entry5_bounds_count_and_draws_from_the_current_position() {
    use dcpu32_gpi::pmgre::{resolve_entry4, resolve_entry5};
    let mut buffer = [0; 8];
    let mut ps = Gpi::new(&mut buffer, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let start = Point::new(1, 0);
    assert_eq!(
        resolve_entry4(14).unwrap()(&mut ps, start, 0, 0x4018),
        Ok(1)
    );
    let entry = resolve_entry5(15).unwrap();
    let points = [Point::new(3, 0), Point::new(3, 1)];
    for count in [-1, 3] {
        assert_eq!(
            entry(&mut ps, &points, count, 0, 0x4019),
            Err(GpiError::INVALID_PARAMETER)
        );
    }
    assert_eq!(
        entry(&mut ps, &points, 2, 0, 0x400c),
        Err(GpiError::INVALID_PARAMETER)
    );
    assert_eq!(ps.position(), start);
    assert_eq!(entry(&mut ps, &points, 1, 0, 0x4019), Ok(1));
    assert_eq!(ps.position(), points[0]);
    assert_eq!(ps.pixels(), &[0, 0, 0, 0, 0, 1, 1, 1]);
    let curve = [points[0], points[1], points[1]];
    assert_eq!(entry(&mut ps, &curve, 3, 0, 0x400c), Ok(1));
    assert_eq!(ps.position(), points[1]);
}

#[test]
fn gre_marker_starts_at_current_position_before_additional_points() {
    let mut buffer = [0; 8];
    let mut ps = Gpi::new(&mut buffer, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_marker(9).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_position(Point::new(1, 0)).unwrap();
    dcpu32_gpi::pmgre::gre_entry5(&mut ps, &[Point::new(2, 1)], 1, 0, 0x403a).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 1, 0, 0, 1, 0, 0]);
    assert_eq!(ps.position(), Point::new(2, 1));
}

#[test]
fn gre_entry6_sets_colors_and_mix_and_restores_each_default() {
    let mut buffer = [0; 1];
    let mut ps = Gpi::new(&mut buffer, 1, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let entry = dcpu32_gpi::pmgre::resolve_entry6(16).unwrap();
    assert!(dcpu32_gpi::pmgre::resolve_entry6(15).is_none());
    for attr in [1, 2] {
        assert_eq!(entry(&mut ps, attr, -2, 0, 0, 0x4219), Ok(1));
    }
    for attr in [3, 4] {
        assert_eq!(entry(&mut ps, attr, 4, 0, 0, 0x4219), Ok(1));
    }
    assert_eq!((ps.foreground(), ps.background()), (-2, -2));
    assert_eq!((ps.mix(), ps.back_mix()), (MixMode::Xor, MixMode::Xor));
    for (attr, value) in [(1, -3), (2, -3), (3, 0), (4, 0)] {
        assert_eq!(entry(&mut ps, attr, value, 1, 0, 0x4219), Ok(1));
    }
    assert_eq!((ps.foreground(), ps.background()), (-3, -3));
    assert_eq!(
        (ps.mix(), ps.back_mix()),
        (MixMode::Overwrite, MixMode::Leave)
    );
    assert_eq!(
        entry(&mut ps, 3, 65540, 0, 0, 0x4219),
        Err(GpiError::INVALID_MIX)
    );
    assert_eq!(
        entry(&mut ps, 2, -2, 0, 1, 0x4219),
        Err(GpiError::INVALID_PARAMETER)
    );
    assert_eq!((ps.background(), ps.mix()), (-3, MixMode::Overwrite));
}

#[test]
fn geometric_stroke_fills_crossing_once_and_consumes_path() {
    let mut buffer = [0; 81];
    let mut ps = Gpi::new(&mut buffer, 9, 9, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_mix(MixMode::Xor).unwrap();
    ps.set_line_width_geom(3).unwrap();
    assert!(ps.set_line_width_geom(-1).is_err());
    assert_eq!(ps.line_width_geom(), 3);
    ps.begin_path(1).unwrap();
    ps.set_position(Point::new(2, 4)).unwrap();
    ps.line(Point::new(6, 4)).unwrap();
    ps.set_position(Point::new(4, 2)).unwrap();
    ps.line(Point::new(4, 6)).unwrap();
    ps.end_path().unwrap();
    assert!(ps.stroke_path(1, 1).is_err());
    ps.stroke_path(1, 0).unwrap();
    for y in 0..9 {
        for x in 0..9 {
            let inside = ((1..=7).contains(&x) && (3..=5).contains(&y))
                || ((3..=5).contains(&x) && (1..=7).contains(&y));
            assert_eq!(ps.pel_at(Point::new(x, y)).unwrap() == Rgb::WHITE, inside);
        }
    }
    assert_eq!(ps.position(), Point::new(4, 6));
    assert!(ps.stroke_path(1, 0).is_err());
}

#[test]
fn wide_stroke_bounds_follow_caps_and_joins_before_device_clipping() {
    use dcpu32_gpi::{path::{FillMode, MPATH_STROKE}, segments::SegmentStore, transform::MatrixMode, DCTL_BOUNDARY};
    let segments = SegmentStore::new();
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_draw_control(&segments, DCTL_BOUNDARY, 1).unwrap();
    let one = 1 << 16;
    ps.set_viewing_transform(&[0, one, 0, -one, 0, 0, 20, 30], MatrixMode::Replace).unwrap();
    let capture = |ps: &mut Gpi<'_>, points: &[Point]| {
        ps.begin_path(1).unwrap();
        ps.set_position(points[0]).unwrap();
        ps.poly_line(&points[1..]).unwrap();
        ps.end_path().unwrap();
    };

    let horizontal = [Point::new(2, 4), Point::new(6, 4)];
    ps.set_line_width_geom(4).unwrap();
    ps.set_line_end(1).unwrap();
    capture(&mut ps, &horizontal);
    ps.stroke_path(1, 0).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(2, 2, 6, 6)));

    ps.reset_boundary_data().unwrap();
    ps.set_line_end(3).unwrap();
    capture(&mut ps, &horizontal);
    ps.modify_path(1, MPATH_STROKE).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN)));
    ps.set_line_width_geom(1).unwrap();
    ps.set_line_end(1).unwrap();
    ps.fill_path(1, FillMode::Alternate).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(0, 2, 8, 6)));

    ps.reset_boundary_data().unwrap();
    ps.set_line_width_geom(6).unwrap();
    ps.set_line_end(2).unwrap();
    capture(&mut ps, &[Point::new(2, 2), Point::new(6, 6)]);
    ps.stroke_path(1, 0).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(-2, -2, 10, 10)));

    ps.set_line_width_geom(4).unwrap();
    ps.set_line_end(1).unwrap();
    let apex = [Point::new(0, 0), Point::new(4, 4), Point::new(8, 0)];
    for (join, top) in [(1, 5), (2, 6), (3, 7)] {
        ps.reset_boundary_data().unwrap();
        ps.set_line_join(join).unwrap();
        capture(&mut ps, &apex);
        ps.stroke_path(1, 0).unwrap();
        assert_eq!(ps.query_boundary_data(), Ok(Rect::new(-2, -2, 9, top)));
    }

    // Recorded on OS/2 4.99 using a memory DC and the EGA display driver.
    for view in [
        [one, 0, 0, 0, one, 0, 0, 0],
        [0, one, 0, -one, 0, 0, 50, 5],
        [2 * one, 0, 0, 0, 2 * one, 0, 5, 5],
    ] {
        ps.set_viewing_transform(&view, MatrixMode::Replace).unwrap();
        for (start, end, cap, width, expected) in [
            (Point::new(10, 20), Point::new(30, 20), 3, 3, Rect::new(8, 18, 31, 21)),
            (Point::new(-10, -20), Point::new(-6, -16), 2, 6, Rect::new(-14, -24, -2, -12)),
            (Point::new(10, 20), Point::new(14, 33), 2, 2, Rect::new(9, 19, 15, 34)),
            (Point::new(10, 20), Point::new(13, 36), 2, 3, Rect::new(8, 18, 15, 38)),
        ] {
            ps.reset_boundary_data().unwrap();
            ps.set_line_end(cap).unwrap();
            ps.set_line_width_geom(width).unwrap();
            capture(&mut ps, &[start, end]);
            ps.stroke_path(1, 0).unwrap();
            assert_eq!(ps.query_boundary_data(), Ok(expected));
        }
    }
    assert_eq!(ps.pixels(), &[0; 9]);
}

#[test]
fn stroke_uses_device_pattern_and_retains_path_after_unsupported_transform() {
    use dcpu32_gpi::transform::MatrixMode;
    let mut buffer = [0; 36];
    let mut ps = Gpi::new(&mut buffer, 6, 6, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_pattern(17).unwrap();
    ps.set_line_width_geom(2).unwrap();
    ps.begin_path(1).unwrap();
    ps.set_position(Point::new(1, 3)).unwrap();
    ps.line(Point::new(5, 3)).unwrap();
    ps.end_path().unwrap();
    ps.set_model_transform(&[2 << 16], MatrixMode::Replace)
        .unwrap();
    assert_eq!(ps.stroke_path(1, 0), Err(GpiError::UNSUPPORTED));
    ps.set_model_transform(&[], MatrixMode::Replace).unwrap();
    ps.stroke_path(1, 0).unwrap();
    assert!(ps.pixels().iter().any(|&v| v == 1));
    for x in 1..5 {
        let a = ps.pel_at(Point::new(x, 2)).unwrap();
        let b = ps.pel_at(Point::new(x, 3)).unwrap();
        assert_ne!(a, b);
    }
    let before: [u8; 36] = ps.pixels().try_into().unwrap();
    ps.set_line_width_geom(0).unwrap();
    ps.begin_path(1).unwrap();
    ps.line(Point::new(0, 0)).unwrap();
    ps.end_path().unwrap();
    ps.stroke_path(1, 0).unwrap();
    assert_eq!(ps.pixels(), before);
}

#[test]
fn geometric_line_ends_only_apply_to_open_figure_endpoints() {
    for cap in [1, 2, 3] {
        let mut pixels = [0; 225];
        let mut ps = Gpi::new(&mut pixels, 15, 15, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        ps.set_line_join(2).unwrap();
        ps.set_line_end(cap).unwrap();
        let saved = ps.save().unwrap();
        ps.set_line_end(0).unwrap();
        assert_eq!(ps.line_end(), 3);
        ps.restore(saved).unwrap();
        assert!(ps.set_line_end(4).is_err());
        assert_eq!(ps.line_end(), cap);
        ps.set_foreground(-2).unwrap();
        ps.set_line_width_geom(5).unwrap();
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(4, 6)).unwrap();
        ps.line(Point::new(4, 6)).unwrap();
        ps.line(Point::new(9, 6)).unwrap();
        ps.end_path().unwrap();
        ps.stroke_path(1, 0).unwrap();
        let lit = |x, y| ps.pel_at(Point::new(x, y)).unwrap() == Rgb::WHITE;
        assert_eq!(lit(2, 6), cap != 1);
        assert_eq!(lit(11, 8), cap == 2);
        assert!(lit(4, 8));
        ps.erase();
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(4, 6)).unwrap();
        ps.line(Point::new(9, 6)).unwrap();
        ps.close_figure().unwrap();
        ps.end_path().unwrap();
        ps.stroke_path(1, 0).unwrap();
        assert_eq!(ps.pel_at(Point::new(2, 6)).unwrap(), Rgb::WHITE);
        assert_eq!(ps.pel_at(Point::new(2, 8)).unwrap(), Rgb::BLACK);
    }
}

#[test]
fn square_cap_rotates_with_diagonal_and_extends_the_stroke_bounds() {
    let mut pixels = [0; 225];
    let mut ps = Gpi::new(&mut pixels, 15, 15, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_line_end(2).unwrap();
    ps.set_line_width_geom(7).unwrap();
    ps.begin_path(1).unwrap();
    ps.set_position(Point::new(5, 8)).unwrap();
    ps.line(Point::new(9, 12)).unwrap();
    ps.end_path().unwrap();
    ps.stroke_path(1, 0).unwrap();
    assert_eq!(ps.pel_at(Point::new(13, 12)).unwrap(), Rgb::WHITE);
    assert_eq!(ps.pel_at(Point::new(14, 12)).unwrap(), Rgb::BLACK);
}

#[test]
fn gre_line_bundle_updates_selected_attributes_atomically() {
    let mut pixels = [0; 16];
    let mut ps = Gpi::new(&mut pixels, 4, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let gre = dcpu32_gpi::pmgre::resolve_entry7(17).unwrap();
    let mut bundle = [0; 26];
    bundle[12..16].copy_from_slice(&(3i32 << 16).to_le_bytes());
    bundle[16..20].copy_from_slice(&7i32.to_le_bytes());
    bundle[22..24].copy_from_slice(&1u16.to_le_bytes());
    assert!(gre(&mut ps, 1, 0, 0xb0, &bundle[..20], 0, 0x4218).is_err());
    assert_eq!(ps.line_width(), 1 << 16);
    gre(&mut ps, 1, 0, 0xb0, &bundle, 0, 0x4218).unwrap();
    assert_eq!(
        (ps.line_width(), ps.line_width_geom(), ps.line_end()),
        (3 << 16, 7, 1)
    );
    let level = ps.save().unwrap();
    assert_eq!(ps.set_line_width(2 << 16), Ok(true));
    assert_eq!(ps.set_line_width(1 << 15), Ok(false));
    assert!(ps.set_line_width(-1).is_err());
    ps.restore(level).unwrap();
    assert_eq!(ps.line_width(), 3 << 16);
    ps.set_foreground(-2).unwrap();
    ps.line(Point::new(4, 0)).unwrap();
    assert_eq!(
        ps.pixels(),
        &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1]
    );
    gre(&mut ps, 1, 0x90, 0x90, &[], 0, 0x4218).unwrap();
    assert_eq!(
        (ps.line_width(), ps.line_width_geom(), ps.line_end()),
        (1 << 16, 7, 3)
    );
}

#[test]
fn packed_line_attributes_preserve_unselected_bytes_and_report_defaults() {
    let mut pixels = [0; 1];
    let mut ps = Gpi::new(&mut pixels, 1, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    assert_eq!(ps.query_attrs(1, 0, &mut []), Ok(0x1f5));
    let mut values = [0xa5; 26];
    values[20..22].copy_from_slice(&8u16.to_le_bytes());
    ps.set_attrs(1, 0x40, 0x80, &values).unwrap();
    assert_eq!(ps.query_attrs(1, 0, &mut []), Ok(0x1b5));
    let mut output = [0xcc; 24];
    assert!(ps.query_attrs(1, 0xc0, &mut output[..23]).is_err());
    assert_eq!(output, [0xcc; 24]);
    ps.query_attrs(1, 0x40, &mut output).unwrap();
    assert_eq!(&output[20..22], &[8, 0]);
    assert!(output[..20].iter().chain(&output[22..]).all(|&b| b == 0xcc));
    assert!(ps.set_attrs(1, 0x40, 0, &[0; 22]).is_err());
    ps.set_attrs(1, 0x40, 0x40, &[]).unwrap();
    assert_eq!(ps.query_attrs(1, 0, &mut []), Ok(0x1f5));
}

#[test]
fn retained_tag_preserves_signed_order_and_area_restrictions() {
    use dcpu32_gpi::{path::FillMode, segments::SegmentStore};
    let mut store = SegmentStore::new();
    let mut pixels = [0; 4];
    let mut ps = Gpi::new(&mut pixels, 2, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    assert_eq!(store.query_tag(&ps), Ok(0));
    store.set_tag(&mut ps, 42).unwrap();
    let saved = ps.save().unwrap();
    store.open(1).unwrap();
    store.set_tag(&mut ps, -37).unwrap();
    let mut order = [0; 6];
    assert_eq!(store.query_element_bytes(0, &mut order), Ok(6));
    assert_eq!(order, [0x23, 4, 0xdb, 0xff, 0xff, 0xff]);
    assert!(store.query_tag(&ps).is_err());
    assert_eq!(ps.tag(), 42);
    ps.begin_area(FillMode::Alternate, false).unwrap();
    assert!(store.set_tag(&mut ps, 19).is_err());
    assert_eq!(store.element_count(1), Ok(1));
    ps.end_area().unwrap();
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(store.query_tag(&ps), Ok(-37));
    ps.restore(saved).unwrap();
    assert_eq!(ps.tag(), 42);
}

#[test]
fn pick_aperture_keeps_page_center_and_converts_default_cell_extent() {
    let mut pixels = [0; 400];
    let mut ps = Gpi::new(&mut pixels, 20, 20, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    assert_eq!(ps.pick_aperture_size(), Point::new(14, 14));
    ps.set_pick_aperture_position(Point::new(-3, 5)).unwrap();
    ps.set_page_viewport(Rect::new(3, 4, 43, 14)).unwrap();
    ps.set_pick_aperture_size(0, None).unwrap();
    assert_eq!(ps.pick_aperture_size(), Point::new(7, 27));
    assert_eq!(ps.pick_aperture_position(), Point::new(-3, 5));
    let mut rect = Rect::new(1, -3, 6, 2);
    dcpu32_gpi::pmgre::gre_entry4_rect(&mut ps, &mut rect, 0, 0x40ad).unwrap();
    assert_eq!(ps.pick_aperture_position(), Point::new(3, -1));
    assert!(ps
        .set_pick_aperture_position(Point::new(i32::MAX, 0))
        .is_err());
    assert!(ps.set_pick_aperture_size(2, None).is_err());
    assert_eq!(ps.pick_aperture_size(), Point::new(5, 5));
    assert_eq!(ps.pick_aperture_position(), Point::new(3, -1));
}

#[test]
fn bitmap_pick_apertures_include_the_upper_and_right_device_pels() {
    use dcpu32_gpi::{
        bitmap::BitmapInfo, device::PU_PELS,
        segments::{Element, PointOrderStorage, SegmentAttr, SegmentStore},
        DCTL_CORRELATE, DCTL_DISPLAY,
    };
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut surface = [0; 18 * 8];
    let mut raster = [0; 12 * 8];
    let mut palette = [Rgb::BLACK; 16];
    let mut segments = SegmentStore::new();
    let mut ps = Gpi::new_memory(&mut surface, 18, 8, &colors).unwrap();
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 18, height: 8, bits: 4 }, None, &mut raster, &mut palette,
    ).unwrap());
    ps.set_ps(&mut segments, Point::default(), PU_PELS).unwrap();
    ps.set_bitmap(&mut bitmap).unwrap();
    ps.set_draw_control(&segments, DCTL_CORRELATE, 1).unwrap();
    ps.set_draw_control(&segments, DCTL_DISPLAY, 0).unwrap();

    let pel = Point::new(8, 4);
    for (size, center, status) in [
        (Point::new(1, 1), Point::new(7, 3), 2),
        (Point::new(1, 1), Point::new(6, 3), 1),
        (Point::new(0, 0), pel, 2),
        (Point::new(0, 0), Point::new(7, 4), 1),
        (Point::new(3, 3), Point::new(6, 2), 2),
        (Point::new(3, 3), Point::new(10, 5), 1),
    ] {
        ps.set_pick_aperture_size(2, Some(size)).unwrap();
        ps.set_pick_aperture_position(center).unwrap();
        assert_eq!(ps.pick_aperture_size(), size);
        assert_eq!(ps.pick_aperture_position(), center);
        assert_eq!(ps.draw_status(|ps| ps.set_pel_at(pel)), Ok(status));
    }

    ps.set_page_viewport(Rect::new(0, 0, 9, 4)).unwrap();
    ps.set_pick_aperture_size(2, Some(Point::default())).unwrap();
    for (center, status) in [(Point::new(9, 5), 2), (Point::new(10, 5), 1)] {
        ps.set_pick_aperture_position(center).unwrap();
        assert_eq!(ps.draw_status(|ps| ps.set_pel_at(pel)), Ok(status));
    }
    ps.set_page_viewport(Rect::new(0, 0, 18, 8)).unwrap();

    ps.set_draw_control(&segments, DCTL_CORRELATE, 0).unwrap();
    let mut fillet_bytes = [0; 18];
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    segments.set_initial_segment_attr(SegmentAttr::Detectable, true);
    segments.open(1).unwrap();
    segments.record(Element::Tag(32)).unwrap();
    segments.record(Element::Move(Point::default())).unwrap();
    segments.poly_fillet(
        &mut ps, &[Point::new(8, 8), Point::new(16, 0)],
        Some(&mut PointOrderStorage { bytes: Some(&mut fillet_bytes) }),
    ).unwrap();
    segments.close().unwrap();
    for (size, center, hits) in [
        (Point::new(1, 1), Point::new(8, 2), 1),
        (Point::new(1, 1), Point::new(8, 1), 0),
        (Point::new(0, 0), Point::new(8, 3), 1),
        (Point::new(0, 0), Point::new(8, 2), 0),
    ] {
        ps.set_pick_aperture_size(2, Some(size)).unwrap();
        let mut pairs = [[0; 2]];
        assert_eq!(segments.correlate_segment(1, 1, center, 1, 1, &mut pairs, &mut ps), Ok(hits));
        if hits == 1 {
            assert_eq!(pairs, [[1, 32]]);
        }
    }
}

#[test]
fn direct_pick_list_stays_readable_at_capacity_and_clears_on_reset() {
    use dcpu32_gpi::{device::GRES_ALL, segments::SegmentStore, DCTL_CORRELATE, GpiError};
    let mut store = SegmentStore::new();
    let mut pixels = [0; 9];
    let mut ps = Gpi::new(&mut pixels, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let center = Point::new(1, 1);
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).unwrap();
    ps.set_pick_aperture_position(center).unwrap();
    ps.set_draw_control(&store, DCTL_CORRELATE, 1).unwrap();
    for tag in -32..32 {
        ps.set_tag(tag).unwrap();
        assert_eq!(ps.draw_status(|ps| ps.set_pel_at(center)), Ok(2));
    }
    assert_eq!(ps.query_pick_count(), Ok(64));
    assert_eq!(ps.draw_status(|ps| ps.set_pel_at(center)), Ok(2));
    ps.set_tag(32).unwrap();
    assert_eq!(ps.draw_status(|ps| ps.set_pel_at(center)), Err(GpiError::CAPACITY));
    let first = ps.query_pick_data(1).unwrap().tag;
    let last = ps.query_pick_data(64).unwrap().tag;
    assert_eq!((first, last), (-32, 31));
    ps.reset_ps(&mut store, GRES_ALL).unwrap();
    assert_eq!(ps.query_pick_count(), Ok(0));
    assert!(matches!(ps.query_pick_data(1), Err(GpiError::INVALID_PARAMETER)));
}

#[test]
fn segment_pick_counts_distinct_nonzero_tags_beyond_output_capacity() {
    use dcpu32_gpi::segments::{Element, SegmentStore};
    let mut store = SegmentStore::new();
    let mut pixels = [0; 9];
    let mut ps = Gpi::new(&mut pixels, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let center = Point::new(1, 1);
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1)))
        .unwrap();
    ps.set_tag(88).unwrap();
    store.open(3).unwrap();
    for (tag, point) in [
        (0, center),
        (-7, center),
        (2, center),
        (-7, center),
        (5, Point::new(2, 1)),
    ] {
        store.record(Element::Tag(tag)).unwrap();
        store.record(Element::Pel(point)).unwrap();
    }
    store.close().unwrap();
    let mut out = [[-1; 2]; 3];
    assert_eq!(
        store.correlate_segment(3, 1, center, 1, 2, &mut out, &mut ps),
        Ok(2)
    );
    assert_eq!(out, [[3, -7], [0, 0], [-1, -1]]);
    assert_eq!(ps.pick_aperture_position(), Point::default());
    assert_eq!(ps.tag(), 88);
    assert_eq!(ps.pixels(), &[0; 9]);
}

#[test]
fn nested_segment_pick_uses_the_callee_origin_and_resumes_with_its_tag() {
    use dcpu32_gpi::{segments::{Element, SegmentAttr, SegmentStore}, transform::MatrixMode};
    for child_tag in [None, Some(57)] {
        let mut pixels = [0; 24 * 24];
        let mut ps = Gpi::new(&mut pixels, 24, 24, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut store = SegmentStore::new();
        store.open(1).unwrap();
        if let Some(tag) = child_tag {
            store.record(Element::Tag(tag)).unwrap();
        }
        store.record(Element::Line(Point::new(15, 0))).unwrap();
        store.close().unwrap();
        store.set_segment_attr(1, SegmentAttr::Chained, false).unwrap();
        store.open(2).unwrap();
        store.record(Element::Tag(41)).unwrap();
        store.record(Element::Move(Point::new(10, 20))).unwrap();
        store.record_segment_call(1, &[], MatrixMode::Replace, &mut ps).unwrap();
        store.record(Element::Line(Point::new(20, 20))).unwrap();
        store.close().unwrap();
        ps.set_pick_aperture_size(2, Some(Point::new(3, 3))).unwrap();
        let tag = child_tag.unwrap_or(41);
        for (center, expected) in [
            (Point::new(5, 0), [[1, tag], [2, 41]]),
            (Point::new(14, 20), [[2, tag], [0, 0]]),
        ] {
            let mut out = [[-1; 2]; 2];
            assert_eq!(store.correlate_segment(2, 1, center, 1, 2, &mut out, &mut ps), Ok(1));
            assert_eq!(out, expected);
        }
    }
}

#[test]
fn nested_segment_pick_returns_called_segment_then_callers() {
    use dcpu32_gpi::{
        segments::{Element, SegmentAttr, SegmentStore},
        transform::MatrixMode,
    };
    let mut store = SegmentStore::new();
    let mut pixels = [0; 25];
    let mut ps = Gpi::new(&mut pixels, 5, 5, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let center = Point::new(2, 1);
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1)))
        .unwrap();
    ps.set_tag(88).unwrap();
    store.open(3).unwrap();
    store.record(Element::Tag(30)).unwrap();
    store.record(Element::Pel(Point::new(0, 1))).unwrap();
    store.record(Element::Pel(Point::new(0, 1))).unwrap();
    store.close().unwrap();
    store.set_segment_attr(3, SegmentAttr::Chained, false).unwrap();
    store.open(2).unwrap();
    store.record(Element::Tag(20)).unwrap();
    store
        .record_segment_call(3, &[], MatrixMode::Add, &mut ps)
        .unwrap();
    store.close().unwrap();
    store.set_segment_attr(2, SegmentAttr::Chained, false).unwrap();
    store.open(1).unwrap();
    store.record(Element::Tag(10)).unwrap();
    store
        .record_segment_call(
            2,
            &[65536, 0, 0, 0, 65536, 0, 2, 0, 1],
            MatrixMode::Add,
            &mut ps,
        )
        .unwrap();
    store.record(Element::Pel(center)).unwrap();
    store.close().unwrap();
    let mut out = [[-1; 2]; 8];
    assert_eq!(
        store.correlate_segment(1, 1, center, 2, 4, &mut out, &mut ps),
        Ok(2)
    );
    assert_eq!(out, [[3, 30], [2, 20], [1, 10], [0, 0], [1, 30], [0, 0], [0, 0], [0, 0]]);
    assert_eq!(ps.query_pick_count(), Ok(2));
    let hit = ps.query_pick_data(1).unwrap();
    assert_eq!((hit.segment, hit.element, hit.tag, hit.depth), (3, 6, 30, 2));
    let mut stack = [0xff; 14];
    assert_eq!(ps.query_stack_format0(1, &mut stack[..7]), Ok((2, true)));
    assert_eq!(stack[..8], [12, 0, 10, 0, 0, 0, 12, 0xff]);
    assert_eq!(ps.query_stack_format0(1, &mut stack), Ok((2, false)));
    assert_eq!(stack, [12, 0, 10, 0, 0, 0, 12, 0, 20, 0, 0, 0, 0xff, 0xff]);
    assert_eq!(ps.query_stack_format0(2, &mut []), Ok((0, false)));
    assert!(matches!(ps.query_stack_format0(3, &mut stack), Err(dcpu32_gpi::GpiError::INVALID_PARAMETER)));
    for (id, attr) in [
        (1, SegmentAttr::Detectable),
        (1, SegmentAttr::PropVisible),
        (1, SegmentAttr::PropDetectable),
    ] {
        store.set_segment_attr(id, attr, true).unwrap();
    }
    store.set_segment_attr(3, SegmentAttr::Visible, false).unwrap();
    assert_eq!(
        store.correlate_from(1, 1, 0, center, 1, 2, &mut out, &mut ps),
        Ok(2)
    );
    assert_eq!(out[..2], [[3, 30], [2, 20]]);
    store.set_segment_attr(1, SegmentAttr::PropDetectable, false).unwrap();
    assert_eq!(
        store.correlate_segment(1, 0, center, 0, 1, &mut [], &mut ps),
        Ok(1)
    );
    assert_eq!(ps.tag(), 88);
    assert_eq!(ps.pixels(), &[0; 25]);
}

#[test]
fn chain_pick_follows_priority_range_and_stops_at_zero() {
    use dcpu32_gpi::segments::{Element, SegmentAttr, SegmentStore};
    let mut store = SegmentStore::new();
    let mut pixels = [0; 9];
    let mut ps = Gpi::new(&mut pixels, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let p = Point::new(1, 1);
    let mut out = [[-1; 2]; 4];
    for id in [5, 9, 2, 0, 7] {
        store.open(id).unwrap();
        store.record(Element::Tag(4)).unwrap();
        store.record(Element::Pel(p)).unwrap();
        store.close().unwrap();
    }
    store.set_priority(2, 5, false).unwrap();
    store
        .set_segment_attr(9, SegmentAttr::Detectable, true)
        .unwrap();
    assert_eq!(store.correlate_chain(1, p, 2, 2, &mut out, &mut ps), Ok(3));
    assert_eq!(out, [[2, 4], [0, 0], [5, 4], [0, 0]]);
    assert_eq!(store.correlate_chain(0, p, 1, 1, &mut out, &mut ps), Ok(1));
    assert_eq!(out[0], [9, 4]);
    for (first, last, count) in [(2, 5, 2), (5, 5, 1), (5, 2, 2), (5, 88, 2), (7, 7, 1)] {
        assert_eq!(
            store.correlate_from(first, last, 1, p, 0, 1, &mut [], &mut ps),
            Ok(count)
        );
    }
    assert!(store
        .correlate_from(88, 5, 1, p, 0, 1, &mut [], &mut ps)
        .is_err());
}

#[test]
fn dynamic_redraw_after_edit_preserves_other_segments() {
    use dcpu32_gpi::{segments::{EditMode, Element, SegmentAttr, SegmentStore}, DCTL_DYNAMIC};
    let mut store = SegmentStore::new();
    let mut pixels = [0; 6];
    let mut ps = Gpi::new(&mut pixels, 6, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    for (id, x) in [(7, 0), (3, 1), (6, 2), (9, 3)] {
        store.set_initial_segment_attr(SegmentAttr::Dynamic, id != 6);
        store.open(id).unwrap();
        store.record(Element::Pel(Point::new(x, 0))).unwrap();
        store.close().unwrap();
    }
    ps.set_draw_control(&store, DCTL_DYNAMIC, 1).unwrap();
    store.draw_chain(&mut ps).unwrap();
    ps.set_foreground(-1).unwrap();
    store.remove_dynamics(8, 3, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 1, 1, 0, 0]);
    assert_eq!(ps.foreground(), -3);
    store.remove_dynamics(7, 3, &mut ps).unwrap();
    store.remove_dynamics(7, 3, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 1, 1, 0, 0]);
    assert_eq!(ps.foreground(), -3);
    ps.set_foreground(-2).unwrap();
    store.open(3).unwrap();
    store.set_edit_mode(EditMode::Replace).unwrap();
    store.set_element_pointer(1).unwrap();
    store.record(Element::Pel(Point::new(4, 0))).unwrap();
    store.close().unwrap();
    store.draw_dynamics(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 1, 1, 1, 0]);
    store.draw_dynamics(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 1, 1, 0, 0]);
    store.remove_dynamics(7, 3, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 1, 1, 1, 0]);
    store.remove_dynamics(7, 3, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 1, 1, 1, 0]);
}

#[test]
fn dynamic_fastchain_inherits_during_xor_and_resets_after_explicit_calls() {
    use dcpu32_gpi::segments::{Element, SegmentAttr, SegmentStore};
    use dcpu32_gpi::transform::{MatrixLf, MatrixMode};

    for (fast, visible, draw_x, remove_x) in [
        (false, true, 0, 0), (true, true, 3, 0), (true, true, 3, 3),
        (false, false, 0, 0), (true, false, 3, 0),
    ] {
        let mut pixels = [0; 12];
        let mut ps = Gpi::new(&mut pixels, 6, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut segments = SegmentStore::new();
        segments.open(1).unwrap();
        segments.record(Element::Color(-2)).unwrap();
        segments.record(Element::Pel(Point::new(1, 0))).unwrap();
        segments.close().unwrap();
        segments.set_segment_attr(1, SegmentAttr::FastChain, fast).unwrap();
        segments.set_segment_attr(1, SegmentAttr::Visible, visible).unwrap();
        segments.open(2).unwrap();
        segments.record(Element::Pel(Point::new(1, 1))).unwrap();
        segments.close().unwrap();

        let shift = |x| [65536, 0, 0, 0, 65536, 0, x, 0, 1];
        ps.set_foreground(-1).unwrap();
        ps.set_position(Point::new(2, 1)).unwrap();
        ps.set_model_transform(&shift(3), MatrixMode::Replace).unwrap();
        segments.draw_dynamics(&mut ps).unwrap();
        assert_eq!(ps.foreground(), -3);
        assert_eq!(ps.position(), Point::default());
        assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);
        for y in 0..2 {
            let ink = if visible || y == 1 { Rgb::WHITE } else { Rgb::BLACK };
            assert_eq!(ps.pel_at(Point::new(draw_x + 1, y)), Ok(ink));
            assert_eq!(ps.pel_at(Point::new(4 - draw_x, y)), Ok(Rgb::BLACK));
        }

        ps.set_foreground(-1).unwrap();
        ps.set_position(Point::new(2, 1)).unwrap();
        ps.set_model_transform(&shift(if fast { remove_x } else { 3 }), MatrixMode::Replace).unwrap();
        segments.remove_dynamics(1, 2, &mut ps).unwrap();
        if draw_x == remove_x {
            assert_eq!(ps.pixels(), &[0; 12]);
        } else {
            for y in 0..2 {
                let ink = if visible || y == 1 { Rgb::WHITE } else { Rgb::BLACK };
                for x in [1, 4] {
                    assert_eq!(ps.pel_at(Point::new(x, y)), Ok(ink));
                }
            }
        }
        assert_eq!(ps.foreground(), -3);
        assert_eq!(ps.position(), Point::default());
        assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);
    }
}

#[test]
fn removing_dynamics_checks_the_visibility_at_removal() {
    use dcpu32_gpi::segments::{Element, SegmentAttr, SegmentStore};

    for (visible_when_drawn, lit) in [(true, Rgb::WHITE), (false, Rgb::BLACK)] {
        let mut pixels = [0; 3];
        let mut ps = Gpi::new(&mut pixels, 3, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut segments = SegmentStore::new();
        let point = Point::new(1, 0);
        segments.open(1).unwrap();
        segments.record(Element::Color(-2)).unwrap();
        segments.record(Element::Pel(point)).unwrap();
        segments.close().unwrap();
        segments.set_segment_attr(1, SegmentAttr::Visible, visible_when_drawn).unwrap();
        segments.draw_dynamics(&mut ps).unwrap();
        assert_eq!(ps.pel_at(point), Ok(lit));
        segments.set_segment_attr(1, SegmentAttr::Visible, !visible_when_drawn).unwrap();
        segments.remove_dynamics(1, 1, &mut ps).unwrap();
        assert_eq!(ps.pel_at(point), Ok(Rgb::WHITE));
        segments.set_segment_attr(1, SegmentAttr::Visible, true).unwrap();
        segments.remove_dynamics(1, 1, &mut ps).unwrap();
        let remaining = if visible_when_drawn { Rgb::BLACK } else { Rgb::WHITE };
        assert_eq!(ps.pel_at(point), Ok(remaining));
    }
}

#[test]
fn removing_fastchain_uses_the_current_color_pen_and_line_type() {
    use dcpu32_gpi::segments::{Element, SegmentStore};
    use dcpu32_gpi::LineStyle;

    let target = Point::new(4, 2);
    for (foreground, position, style) in [
        (-1, Point::new(0, 2), LineStyle::Solid),
        (-2, Point::new(0, 2), LineStyle::Solid),
        (-2, Point::new(0, 2), LineStyle::Alternate),
        (-2, Point::new(0, 1), LineStyle::Solid),
    ] {
        let mut pixels = [0; 15];
        let mut expected = [0; 15];
        let mut ps = Gpi::new(&mut pixels, 5, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut segments = SegmentStore::new();
        segments.open(1).unwrap();
        segments.record(Element::Color(-2)).unwrap();
        segments.record(Element::Move(Point::new(2, 0))).unwrap();
        segments.close().unwrap();
        segments.open(2).unwrap();
        segments.record(Element::Line(target)).unwrap();
        segments.close().unwrap();
        segments.draw_dynamics(&mut ps).unwrap();
        expected.copy_from_slice(ps.pixels());

        let mut direct = Gpi::new(&mut expected, 5, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        for space in [&mut ps, &mut direct] {
            space.set_foreground(foreground).unwrap();
            space.set_position(position).unwrap();
            space.set_line_style(style).unwrap();
        }
        direct.set_mix(MixMode::Xor).unwrap();
        direct.line(target).unwrap();
        segments.remove_dynamics(2, 2, &mut ps).unwrap();
        assert_eq!(ps.pixels(), direct.pixels());
        assert_eq!(ps.foreground(), -3);
        assert_eq!(ps.position(), Point::default());
    }
}

#[test]
fn dynamic_range_follows_chain_order_to_the_last_reachable_segment() {
    use dcpu32_gpi::segments::{Element, SegmentStore};

    for (first, last, remaining) in [
        (2, 3, [0, 0, 0, 1]),
        (3, 2, [1, 1, 0, 0]),
        (3, 99, [1, 1, 0, 0]),
        (99, 3, [1, 1, 1, 1]),
    ] {
        let mut pixels = [0; 4];
        let mut ps = Gpi::new(&mut pixels, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut segments = SegmentStore::new();
        for (id, x) in [(2, 0), (4, 1), (3, 2), (5, 3)] {
            segments.open(id).unwrap();
            segments.record(Element::Color(-2)).unwrap();
            segments.record(Element::Pel(Point::new(x, 0))).unwrap();
            segments.close().unwrap();
        }
        segments.draw_dynamics(&mut ps).unwrap();
        assert_eq!(ps.pixels(), &[1; 4]);
        segments.remove_dynamics(first, last, &mut ps).unwrap();
        assert_eq!(ps.pixels(), &remaining);
        segments.draw_dynamics(&mut ps).unwrap();
        assert_eq!(ps.pixels(), &[1; 4]);
        if first == 99 {
            segments.open(first).unwrap();
            segments.record(Element::Color(-2)).unwrap();
            segments.record(Element::Pel(Point::default())).unwrap();
            segments.close().unwrap();
            segments.draw_dynamics(&mut ps).unwrap();
            assert_eq!(ps.pixels(), &[0, 1, 1, 1]);
        }
    }
}

#[test]
fn removing_dynamics_uses_the_current_model_transform() {
    use dcpu32_gpi::{segments::{Element, SegmentAttr, SegmentStore}, transform::{MatrixLf, MatrixMode}};

    for (restore_model, remaining) in [
        (false, [0, 1, 0, 0, 0]),
        (true, [0, 0, 0, 1, 0]),
    ] {
        let mut store = SegmentStore::new();
        let mut pixels = [0; 5];
        let mut ps = Gpi::new(&mut pixels, 5, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        ps.set_foreground(-2).unwrap();
        store.open(1).unwrap();
        store.record(Element::Pel(Point::new(1, 0))).unwrap();
        store.close().unwrap();
        store.set_segment_attr(1, SegmentAttr::Dynamic, true).unwrap();

        store.draw_dynamics(&mut ps).unwrap();
        assert_eq!(ps.pixels(), &[0, 1, 0, 0, 0]);
        let mut shifted = MatrixLf::IDENTITY.0;
        shifted[6] = 2;
        ps.set_model_transform(&shifted, MatrixMode::Replace).unwrap();
        store.draw_dynamics(&mut ps).unwrap();
        assert_eq!(ps.pixels(), &[0, 1, 0, 1, 0]);
        if !restore_model {
            ps.set_model_transform(&shifted, MatrixMode::Replace).unwrap();
        }
        store.remove_dynamics(1, 1, &mut ps).unwrap();
        assert_eq!(ps.pixels(), &remaining);
    }
}

#[test]
fn stop_draw_applies_to_replay_and_survives_ps_restore() {
    use dcpu32_gpi::segments::{Element, SegmentStore};
    let mut store = SegmentStore::new();
    let mut pixels = [0; 4];
    let mut ps = Gpi::new(&mut pixels, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    assert!(!ps.query_stop_draw());
    ps.set_foreground(-2).unwrap();
    store.open(1).unwrap();
    store.record(Element::Pel(Point::default())).unwrap();
    store.close().unwrap();
    ps.save().unwrap();
    ps.set_stop_draw(true);
    ps.restore(-1).unwrap();
    let stopped = Err(GpiError::STOP_DRAW_OCCURRED);
    assert_eq!(store.draw_chain(&mut ps), stopped);
    assert_eq!(store.draw_from(1, 1, &mut ps), stopped);
    assert_eq!(store.draw_segment(1, &mut ps), stopped);
    assert_eq!(store.draw_dynamics(&mut ps), stopped);
    ps.set_pel_at(Point::new(1, 0)).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 0, 0]);
    ps.set_stop_draw(false);
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 0, 0]);
}

#[test]
fn segment_error_reports_buffer_offsets_and_nested_element_position() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcLong,
        segments::{Element, GraphicsElement, SegmentAttr, SegmentError, SegmentErrorContext::*, SegmentStore},
        transform::{MatrixLf, MatrixMode},
    };
    let mut pixels = [0; 1];
    let mut ps = Gpi::new(&mut pixels, 1, 1, &[Rgb::BLACK]).unwrap();
    let mut store = SegmentStore::new();
    assert_eq!(store.segment_error(), None);
    store.open(1).unwrap();
    let bad_data = [0x00, 0x86, 4, 0, 0, 0, 0];
    let mut used = 0;
    assert_eq!(store.put_data(PcLong, &bad_data, &mut used, &mut ps), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(used, 1);
    assert_eq!(store.segment_error(), Some(SegmentError { id: 1, context: Data, position: 1 }));

    let bad_element = GraphicsElement {
        kind: 1, description: b"", orders: &[0x00, 0x00, 0x86, 16], wide_coordinates: true,
    };
    assert_eq!(store.element(&bad_element, &mut ps), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(store.segment_error(), Some(SegmentError { id: 1, context: Element, position: 2 }));
    store.close().unwrap();

    store.open(2).unwrap();
    let orders = [0x21, 8, 0xff, 0xff, 0xff, 0x7f, 0, 0, 0, 0, 0xa1, 2, 1, 0];
    store.put_data(PcLong, &orders, &mut used, &mut ps).unwrap();
    store.close().unwrap();
    store.set_segment_attr(2, SegmentAttr::Chained, false).unwrap();
    store.open(3).unwrap();
    store.record(Element::Call { id: 2, matrix: MatrixLf::IDENTITY, mode: MatrixMode::Replace }).unwrap();
    store.close().unwrap();
    assert_eq!(store.draw_segment(3, &mut ps), Err(GpiError::INVALID_PARAMETER));
    let expected = Some(SegmentError { id: 2, context: Segment, position: 2 });
    assert_eq!(store.segment_error(), expected);
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(store.segment_error(), expected);
}

#[test]
fn put_data_resumes_at_incomplete_order_and_converts_coordinates() {
    use dcpu32_gpi::{metafile::CoordinateFormat::*, segments::SegmentStore};
    let mut pixels = [0; 8];
    let mut ps = Gpi::new(&mut pixels, 8, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut store = SegmentStore::new();
    let data = [0x21, 4, 0xff, 0xff, 0, 0, 0x81, 4, 0, 3, 0, 0];
    let mut used = 99;
    ps.set_foreground(-2).unwrap();
    store.open(1).unwrap();
    store
        .put_data(S370Short, &data[..9], &mut used, &mut ps)
        .unwrap();
    assert_eq!(used, 6);
    assert_eq!(ps.position(), Point::default());
    store
        .put_data(S370Short, &data[used..], &mut used, &mut ps)
        .unwrap();
    assert_eq!(used, 6);
    store.set_element_pointer(0).unwrap();
    assert!(store
        .put_data(S370Short, &data, &mut used, &mut ps)
        .is_err());
    assert_eq!(used, 0);
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 1, 1, 0, 0, 0, 0]);
    ps.set_stop_draw(true);
    assert_eq!(
        store.put_data(
            PcLong,
            &[0x21, 8, 7, 0, 0, 0, 0, 0, 0, 0],
            &mut used,
            &mut ps
        ),
        Err(GpiError::STOP_DRAW_OCCURRED)
    );
    assert_eq!(used, 0);
    ps.set_stop_draw(false);
    store
        .put_data(
            PcLong,
            &[0x21, 8, 7, 0, 0, 0, 0, 0, 0, 0],
            &mut used,
            &mut ps,
        )
        .unwrap();
    assert_eq!((used, ps.position()), (10, Point::new(7, 0)));
    store
        .put_data(PcShort, &[0x21, 4, 5, 0, 0, 0, 0x29], &mut used, &mut ps)
        .unwrap();
    assert_eq!((used, ps.position()), (6, Point::new(5, 0)));
}

#[test]
fn draw_and_retain_move_arc_and_line_write_editable_elements() {
    use dcpu32_gpi::{
        arc::ArcParams,
        segments::{DrawMode, Element, SegmentAttr, SegmentStore},
    };
    let mut pixels = [0; 20 * 20];
    let mut ps = Gpi::new(&mut pixels, 20, 20, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
    store.open(1).unwrap();
    let start = Point::new(18, 10);
    let points = [Point::new(2, 10), Point::new(10, 14)];
    let ellipse = ArcParams { p: 2, q: 1, r: 0, s: 0 };
    store.move_to(&mut ps, start).unwrap();
    assert_eq!(ps.position(), start);
    store.set_arc_params(&mut ps, ellipse).unwrap();
    store.point_arc(&mut ps, points).unwrap();
    assert_eq!(ps.arc_params(), ellipse);
    assert_eq!(ps.position(), points[1]);
    assert_eq!(ps.pel_at(Point::new(10, 6)), Ok(Rgb::WHITE));
    let tail = Point::new(18, 14);
    store.line_to(&mut ps, tail).unwrap();
    assert_eq!(ps.position(), tail);
    assert_eq!(ps.pel_at(Point::new(15, 14)), Ok(Rgb::WHITE));
    assert_eq!(store.element_count(1), Ok(4));
    store.close().unwrap();
    store.set_draw_mode(DrawMode::Retain).unwrap();
    store.open(1).unwrap();
    store.set_element_pointer(1).unwrap();
    assert_eq!(store.query_element(), Ok(Element::Move(start)));
    store.set_element_pointer(3).unwrap();
    assert_eq!(store.query_element(), Ok(Element::PointArc(points)));
    store.set_element_pointer(4).unwrap();
    assert_eq!(store.query_element(), Ok(Element::Line(tail)));
}

#[test]
fn retained_polyline_copies_input_and_exports_continuation_orders() {
    use dcpu32_gpi::segments::{PolylineStorage, SegmentStore};
    let mut buffer = [0; 260];
    let mut short_buffer = [0; 259];
    let mut pixels = [0; 36];
    let mut ps = Gpi::new(&mut pixels, 36, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let mut store = SegmentStore::new();
    let mut points: [Point; 32] = core::array::from_fn(|i| Point::new(i as i32 + 1, 0));
    store.open(1).unwrap();
    let mut short = PolylineStorage { bytes: Some(&mut short_buffer) };
    assert_eq!(
        store.poly_line(&mut ps, &points, Some(&mut short)),
        Err(GpiError::CAPACITY)
    );
    assert!(short.bytes.is_some());
    assert_eq!(store.element_count(1), Ok(0));
    store.poly_line(&mut ps, &[], None).unwrap();
    let mut storage = PolylineStorage { bytes: Some(&mut buffer) };
    store.poly_line(&mut ps, &points, Some(&mut storage)).unwrap();
    assert!(storage.bytes.is_none());
    assert_eq!(store.element_count(1), Ok(1));
    assert_eq!(store.query_element_info(), Ok((0x81, &[][..], 260)));
    assert_eq!(ps.position(), Point::default());
    points.fill(Point::new(0, 100));
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.position(), Point::new(32, 0));
    assert_eq!(&ps.pixels()[..32], &[1; 32]);
    assert_eq!(&ps.pixels()[32..], &[1, 0, 0, 0]);
    let mut orders = [0; 260];
    assert_eq!(store.get_data(1, &mut 0, &mut None, &mut orders), Ok(260));
    assert_eq!(&orders[..2], &[0x81, 248]);
    assert_eq!(&orders[250..260], &[0x81, 8, 32, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn retained_splines_split_at_complete_bezier_curves() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcLong, PcShort},
        segments::{PointOrderStorage, SegmentStore},
    };
    let mut bytes = [0; 268];
    let mut given_order = [0; 138];
    given_order[..2].copy_from_slice(&[0xe5, 136]);
    let current_points: [Point; 33] = core::array::from_fn(|i| Point::new(i as i32 + 2, 0));
    for (point, out) in (1i16..=34).zip(given_order[2..].chunks_exact_mut(4)) {
        out[..2].copy_from_slice(&point.to_le_bytes());
    }
    let mut pixels = [0; 36];
    let mut ps = Gpi::new(&mut pixels, 36, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    let mut storage = PointOrderStorage { bytes: Some(&mut bytes) };
    assert_eq!(
        store.poly_spline(&mut ps, &current_points[..32], Some(&mut storage)),
        Err(GpiError::INVALID_PARAMETER)
    );
    store.poly_spline(&mut ps, &current_points, Some(&mut storage)).unwrap();
    assert_eq!(store.query_element_info(), Ok((0xa5, &[][..], 268)));
    store.close().unwrap();
    let mut encoded = [0; 268];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcLong), &mut encoded), Ok(268));
    assert_eq!(&encoded[..2], &[0xa5, 240]);
    assert_eq!(&encoded[242..244], &[0xa5, 24]);

    store.open(2).unwrap();
    store.put_data(PcShort, &given_order, &mut 0, &mut ps).unwrap();
    store.close().unwrap();
    let mut wide = [0; 276];
    assert_eq!(store.get_data(2, &mut 0, &mut Some(PcLong), &mut wide), Ok(276));
    assert_eq!(&wide[..2], &[0xe5, 248]);
    assert_eq!(&wide[250..252], &[0xa5, 24]);
    store.put_data(PcLong, &wide, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.position(), Point::new(34, 0));
    assert_eq!(ps.pixels()[0], 0);
    assert_eq!(&ps.pixels()[1..34], &[1; 33]);
    let position_only = [0xe5, 4, 3, 0, 0, 0, 0xa5, 0];
    store.put_data(PcShort, &position_only, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.position(), Point::new(3, 0));
}

#[test]
fn retained_fillets_keep_tangency_across_goca_order_boundaries() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcLong, PcShort},
        segments::{PointOrderStorage, SegmentAttr, SegmentStore},
    };
    const WIDTH: usize = 70;
    let points: [Point; 32] = core::array::from_fn(|i| {
        Point::new(2 * (i as i32 + 1), if i % 2 == 0 { 14 } else { 2 })
    });
    let mut direct = [0; WIDTH * 16];
    let mut retained = [0; WIDTH * 16];
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut expected = Gpi::new(&mut direct, WIDTH as u32, 16, &palette).unwrap();
    let mut ps = Gpi::new(&mut retained, WIDTH as u32, 16, &palette).unwrap();
    expected.set_foreground(-2).unwrap();
    ps.set_foreground(-2).unwrap();
    expected.set_mix(MixMode::Xor).unwrap();
    ps.set_mix(MixMode::Xor).unwrap();
    expected.poly_fillet(&points).unwrap();
    let mut bytes = [0; 268];
    let mut short = [0; 134];
    short[..2].copy_from_slice(&[0xc5, 132]);
    for (point, out) in points.iter().zip(short[6..].chunks_exact_mut(4)) {
        out[..2].copy_from_slice(&(point.x as i16).to_le_bytes());
        out[2..].copy_from_slice(&(point.y as i16).to_le_bytes());
    }
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.open(1).unwrap();
    let mut storage = PointOrderStorage { bytes: Some(&mut bytes) };
    store.poly_fillet(&mut ps, &points, Some(&mut storage)).unwrap();
    assert_eq!(store.query_element_info(), Ok((0x85, &[][..], 268)));
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected.pixels());
    assert_eq!(ps.position(), points[31]);
    let mut native = [0; 268];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcLong), &mut native), Ok(268));
    assert_eq!(&native[242..254], &[61, 0, 0, 0, 8, 0, 0, 0, 0x85, 16, 62, 0]);

    store.open(2).unwrap();
    store.put_data(PcShort, &short, &mut 0, &mut ps).unwrap();
    store.close().unwrap();
    let mut widened = [0; 276];
    assert_eq!(store.get_data(2, &mut 0, &mut Some(PcLong), &mut widened), Ok(276));
    assert_eq!(&widened[..2], &[0xc5, 248]);
    assert_eq!(&widened[250..252], &[0x85, 24]);
    ps.erase();
    store.put_data(PcLong, &widened, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected.pixels());
    assert_eq!(ps.position(), points[31]);
}

#[test]
fn sharp_fillet_order_conversion_preserves_distinct_weights() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcLong, PcShort},
        segments::{PointOrderStorage, SegmentAttr, SegmentStore},
    };
    const COUNT: usize = 13;
    let points: [Point; 2 * COUNT] = core::array::from_fn(|i| {
        Point::new(2 * (i as i32 + 1), if i % 2 == 0 { 14 } else { 2 })
    });
    let weights: [i32; COUNT] = core::array::from_fn(|i| (i as i32 + 1) << 14);
    let mut direct = [0; 56 * 16];
    let mut replay = [0; 56 * 16];
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut expected = Gpi::new(&mut direct, 56, 16, &palette).unwrap();
    let mut ps = Gpi::new(&mut replay, 56, 16, &palette).unwrap();
    expected.set_foreground(-2).unwrap();
    ps.set_foreground(-2).unwrap();
    expected.poly_fillet_sharp(&points, &weights).unwrap();

    let mut bytes = [0; 264];
    let mut storage = PointOrderStorage { bytes: Some(&mut bytes) };
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.open(1).unwrap();
    store.poly_fillet_sharp(&mut ps, &points, &weights, Some(&mut storage)).unwrap();
    assert_eq!(store.query_element_info(), Ok((0xa4, &[][..], 264)));
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected.pixels());

    let mut given = [0; 162];
    given[..2].copy_from_slice(&[0xe4, 160]);
    let (coordinates, encoded_weights) = given[6..].split_at_mut(8 * COUNT);
    for (point, out) in points.iter().zip(coordinates.chunks_exact_mut(4)) {
        out[..2].copy_from_slice(&(point.x as i16).to_le_bytes());
        out[2..].copy_from_slice(&(point.y as i16).to_le_bytes());
    }
    for (&weight, bytes) in weights.iter().zip(encoded_weights.chunks_exact_mut(4)) {
        bytes.copy_from_slice(&weight.to_le_bytes());
    }
    store.open(2).unwrap();
    store.put_data(PcShort, &given, &mut 0, &mut ps).unwrap();
    store.close().unwrap();
    let mut widened = [0; 272];
    assert_eq!(store.get_data(2, &mut 0, &mut Some(PcLong), &mut widened), Ok(272));
    assert_eq!(&widened[..2], &[0xe4, 248]);
    assert_eq!(&widened[250..252], &[0xa4, 20]);
    assert_eq!(&widened[268..], &weights[12].to_le_bytes());
    ps.erase();
    store.put_data(PcLong, &widened, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected.pixels());
    assert_eq!(ps.position(), points[25]);
}

#[test]
fn full_arc_orders_convert_fractional_scale_and_preserve_center() {
    use dcpu32_gpi::{
        arc::ArcParams,
        metafile::CoordinateFormat::{PcLong, PcShort, S370Short},
        segments::{SegmentAttr, SegmentStore},
    };
    let mut surface = [0; 20 * 20];
    let mut ps = Gpi::new(&mut surface, 20, 20, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_arc_params(ArcParams { p: 6, q: 4, r: 0, s: 0 }).unwrap();
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    let short = [0xc7, 6, 8, 0, 7, 0, 0x80, 0];
    store.open(1).unwrap();
    store.put_data(PcShort, &short, &mut 0, &mut ps).unwrap();
    store.close().unwrap();
    let mut wide = [0; 14];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcLong), &mut wide), Ok(14));
    assert_eq!(wide, [0xc7, 12, 8, 0, 0, 0, 7, 0, 0, 0, 0, 0x80, 0, 0]);
    let mut big_endian = [0; 8];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(S370Short), &mut big_endian), Ok(8));
    assert_eq!(big_endian, [0xc7, 6, 0, 8, 0, 7, 0, 0x80]);
    let center = Point::new(8, 7);
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.position(), center);
    assert_eq!(ps.pel_at(Point::new(11, 7)), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(Point::new(8, 9)), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(center), Ok(Rgb::BLACK));
    ps.erase();
    store.put_data(PcLong, &wide, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.pel_at(Point::new(11, 7)), Ok(Rgb::WHITE));

    let current = [0x87, 2, 0, 0x80];
    ps.set_position(Point::new(14, 14)).unwrap();
    store.put_data(S370Short, &current, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.position(), Point::new(14, 14));
    assert_eq!(ps.pel_at(Point::new(17, 14)), Ok(Rgb::WHITE));
    let negative_scale = [0x87, 4, 0, 0, 0, 0x80];
    assert_eq!(store.put_data(PcLong, &negative_scale, &mut 0, &mut ps), Err(GpiError::INVALID_PARAMETER));
}

#[test]
fn segment_control_orders_survive_import_and_export_without_drawing() {
    use dcpu32_gpi::{metafile::CoordinateFormat::{PcLong, PcShort}, segments::SegmentStore};
    let mut surface = [0; 16];
    let mut ps = Gpi::new(&mut surface, 4, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut store = SegmentStore::new();
    let orders = [0, 0x3e, 0];
    let origin = Point::new(1, 2);
    ps.set_position(origin).unwrap();
    store.open(1).unwrap();
    let mut consumed = 0;
    store.put_data(PcLong, &orders, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, orders.len());
    assert_eq!(store.element_count(1), Ok(2));
    store.close().unwrap();
    let mut output = [0xff; 3];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut output), Ok(3));
    assert_eq!(output, orders);
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.position(), origin);
    assert_eq!(ps.pel_at(origin), Ok(Rgb::BLACK));
    assert!(store.put_data(PcLong, &[0x3e, 1], &mut consumed, &mut ps).is_err());
    assert_eq!(consumed, 0);
}

#[test]
fn segment_characteristics_preserve_the_full_original_parameter_range() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort,
        segments::{DrawMode, SegmentAttr, SegmentByteStorage, SegmentStore},
    };
    let mut surface = [0; 16];
    let mut backing = [0; 258];
    let mut storage = SegmentByteStorage { bytes: Some(&mut backing) };
    let ps = Gpi::new(&mut surface, 4, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.set_draw_mode(DrawMode::Draw).unwrap();
    store.open(1).unwrap();
    assert_eq!(store.segment_characteristics(&ps, 7, &[], &mut storage), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(store.segment_characteristics(&ps, 7, &[0; 256], &mut storage), Err(GpiError::INVALID_PARAMETER));
    let mut parameters = [0x53; 255];
    store.segment_characteristics(&ps, 0x107, &parameters, &mut storage).unwrap();
    parameters.fill(0);
    assert!(storage.bytes.is_none());
    store.close().unwrap();
    assert_eq!(store.element_count(1), Ok(1));
    let mut output = [0xff; 259];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut output), Ok(258));
    assert_eq!(output[..3], [0x04, 0, 7]);
    assert_eq!(output[3..258], [0x53; 255]);
    output[258] = 0;
    let mut ps = ps;
    let mut imported = SegmentStore::new();
    imported.open(2).unwrap();
    let mut consumed = 0;
    imported.put_data(PcShort, &output, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, output.len());
    assert_eq!(imported.element_count(2), Ok(2));
}

#[test]
fn raw_segment_edits_preserve_unfinished_orders_and_can_repair_them() {
    use dcpu32_gpi::segments::{Element, SegmentByteEdit, SegmentStore};
    let (mut damaged, mut repaired, mut too_small) = ([0; 16], [0; 16], [0; 4]);
    let mut surface = [0; 16];
    let mut ps = Gpi::new(&mut surface, 4, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    store.record(Element::Move(Point::new(1, 2))).unwrap();
    store.set_segment_offset(1).unwrap();

    let mut rejected = Some(too_small.as_mut_slice());
    assert_eq!(store.edit_segment_bytes(SegmentByteEdit::Write(&[0xff]), &mut rejected), Err(GpiError::CAPACITY));
    assert!(rejected.is_some());
    store.edit_segment_bytes(SegmentByteEdit::Write(&[0xff]), &mut Some(&mut damaged)).unwrap();
    assert_eq!(store.query_segment_offset(), Ok(1));
    assert_eq!(store.segment_data_len(1), Ok(10));
    store.close().unwrap();
    assert_eq!(store.draw_segment(1, &mut ps), Err(GpiError::INVALID_PARAMETER));
    let mut data = [0; 10];
    assert_eq!(store.get_data(1, &mut 0, &mut None, &mut data), Ok(10));
    assert_eq!(data, [0x21, 0xff, 1, 0, 0, 0, 2, 0, 0, 0]);

    store.open(1).unwrap();
    store.set_segment_offset(1).unwrap();
    store.edit_segment_bytes(SegmentByteEdit::Write(&[8]), &mut Some(&mut repaired)).unwrap();
    store.close().unwrap();
    assert_eq!(store.element_count(1), Ok(1));
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.position(), Point::new(1, 2));
}

#[test]
fn segment_byte_edit_cursor_tracks_element_start_and_preserves_a_failed_seek() {
    use dcpu32_gpi::segments::{DrawMode, Element, SegmentAttr, SegmentStore};
    let mut store = SegmentStore::new();
    assert_eq!(store.query_segment_offset(), Err(GpiError::INVALID_HANDLE));
    store.open(1).unwrap();
    assert_eq!(store.query_segment_offset(), Ok(-14));
    store.record(Element::Label(7)).unwrap();
    assert_eq!(store.query_segment_offset(), Ok(0));
    store.record(Element::Label(8)).unwrap();
    assert_eq!(store.query_segment_offset(), Ok(6));
    store.set_segment_offset(-1).unwrap();
    assert_eq!(store.query_segment_offset(), Ok(-1));
    assert_eq!(store.element_pointer(), 2);
    store.set_element_pointer(0).unwrap();
    store.set_segment_offset(3).unwrap();
    assert!(store.delete_between_labels(7, 99).is_err());
    assert_eq!(store.element_pointer(), 0);
    assert_eq!(store.query_segment_offset(), Ok(3));
    store.close().unwrap();
    store.open(1).unwrap();
    assert_eq!(store.query_segment_offset(), Ok(-14));
    store.close().unwrap();

    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
    store.open(2).unwrap();
    assert_eq!(store.query_segment_offset(), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(store.set_segment_offset(0), Err(GpiError::INVALID_PARAMETER));
    store.close().unwrap();
    store.set_initial_segment_attr(SegmentAttr::Chained, false);
    store.open(3).unwrap();
    store.set_segment_offset(0).unwrap();
    assert_eq!(store.query_segment_offset(), Ok(0));
}

#[test]
fn dynamic_world_blt_restores_the_original_bitmap_pixels() {
    use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo}, segments::SegmentStore};
    let bitmap = Bitmap::new(
        BitmapInfo { width: 2, height: 2, bits: 1 },
        &[Rgb::BLACK, Rgb::WHITE],
        &[0x80, 0, 0, 0, 0x40, 0, 0, 0],
    ).unwrap();
    let mut surface = [0; 8];
    let mut ps = Gpi::new(&mut surface, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_pel_at(Point::new(1, 0)).unwrap();
    let original = ps.pixels().to_vec();
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    let points = [Point::new(1, 0), Point::new(3, 2), Point::default(), Point::new(2, 2)];
    store.wc_bit_blt(&mut ps, Some(&bitmap), points, 0xcc, 0).unwrap();
    let points = [Point::default(), Point::new(1, 2), Point::default(), Point::default()];
    store.wc_bit_blt(&mut ps, None, points, 0xff, 0).unwrap();
    store.close().unwrap();

    store.draw_dynamics(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 1, 0, 1, 0, 0, 0]);
    store.remove_dynamics(1, 1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), original);
}

#[test]
fn retained_world_blt_keeps_its_bitmap_and_picks_without_drawing() {
    use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo}, segments::SegmentStore};
    let bitmap = Bitmap::new(
        BitmapInfo { width: 2, height: 2, bits: 1 },
        &[Rgb::BLACK, Rgb::WHITE],
        &[0x80, 0, 0, 0, 0x40, 0, 0, 0],
    ).unwrap();
    let mut surface = [0; 8];
    let mut ps = Gpi::new(&mut surface, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_pick_aperture_size(2, Some(Point::new(1, 1))).unwrap();
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    store.set_tag(&mut ps, 17).unwrap();
    let points = [Point::new(1, 0), Point::new(3, 2), Point::default(), Point::new(2, 2)];
    assert_eq!(store.wc_bit_blt(&mut ps, None, points, 0xcc, 0), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(store.element_count(1), Ok(1));
    store.wc_bit_blt(&mut ps, Some(&bitmap), points, 0xcc, 0).unwrap();
    store.close().unwrap();
    assert_eq!(ps.pixels(), &[0; 8]);

    let mut hits = [[-1; 2]];
    assert_eq!(store.correlate_segment(1, 1, Point::new(1, 0), 1, 1, &mut hits, &mut ps), Ok(1));
    assert_eq!(hits, [[1, 17]]);
    assert_eq!(ps.pixels(), &[0; 8]);
    let mut order = [0; 64];
    let result = store.get_data(1, &mut 0, &mut None, &mut order);
    if let Ok(handle) = u32::try_from(core::ptr::from_ref(&bitmap).addr()) {
        assert_eq!(result, Ok(52));
        assert_eq!(&order[6..12], &[0xd6, 46, 0, 0, 0xcc, 0]);
        assert_eq!(&order[12..16], &handle.to_le_bytes());
    } else {
        assert_eq!(result, Err(GpiError::UNSUPPORTED));
    }
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 1, 0, 0, 1, 0, 0]);
}

#[test]
fn pmgpi_world_blt_order_round_trips_with_device_source_coordinates() {
    use dcpu32_gpi::{metafile::CoordinateFormat::{PcLong, PcShort}, segments::SegmentStore};
    let order = [
        0xd6, 38, 0, 0, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        1, 0, 0, 0, 3, 0, 2, 0,
        0, 0, 1, 0, 0xff, 0xff, 0xfe, 0xff, 4, 0, 0, 0, 5, 0, 0, 0,
    ];
    let mut long = [0; 46];
    let mut short = [0; 38];
    let mut surface = [0; 8];
    let mut ps = Gpi::new(&mut surface, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut store = SegmentStore::new();
    let mut consumed = 0;
    store.open(1).unwrap();
    store.put_data(PcShort, &order, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, order.len());
    store.close().unwrap();
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcLong), &mut long), Ok(46));
    assert_eq!(&long[..14], &[0xd6, 46, 0, 0, 0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(&long[14..30], &[1, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 2, 0, 0, 0]);
    assert_eq!(&long[30..], &order[22..]);

    let mut imported = SegmentStore::new();
    imported.open(2).unwrap();
    let mut bitmap_order = order;
    bitmap_order[4] = 0xcc;
    bitmap_order[6..10].copy_from_slice(&0x0400_2488u32.to_le_bytes());
    let mut bitmap_consumed = 0;
    imported.put_data(PcShort, &bitmap_order, &mut bitmap_consumed, &mut ps).unwrap();
    assert_eq!(bitmap_consumed, 0);
    imported.put_data(PcLong, &long, &mut consumed, &mut ps).unwrap();
    imported.close().unwrap();
    assert_eq!(imported.get_data(2, &mut 0, &mut Some(PcShort), &mut short), Ok(38));
    assert_eq!(short, order);
    imported.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 1, 0, 0, 1, 1, 0]);

    let mut payload_order = bitmap_order;
    payload_order[1] = 36;
    imported.open(3).unwrap();
    imported.put_data(PcShort, &payload_order, &mut bitmap_consumed, &mut ps).unwrap();
    assert_eq!(bitmap_consumed, payload_order.len());
    imported.close().unwrap();
    assert_eq!(imported.get_data(3, &mut 0, &mut Some(PcShort), &mut short), Ok(38));
    assert_eq!(short, payload_order);
    assert_eq!(imported.draw_segment(3, &mut ps), Err(GpiError::INVALID_HANDLE));
    assert_eq!(ps.pixels(), &[0, 1, 1, 0, 0, 1, 1, 0]);

    let mut group = [0; 52];
    group[..12].copy_from_slice(b"\xd2\x0a\x07\0\0\0bitmap");
    group[12..50].copy_from_slice(&payload_order);
    group[50..].copy_from_slice(&[0x49, 0]);
    imported.open(4).unwrap();
    let mut exported_group = group;
    exported_group[13] = 38;
    assert_eq!(
        imported.put_data(PcShort, &exported_group, &mut bitmap_consumed, &mut ps),
        Err(GpiError::INVALID_PARAMETER)
    );
    assert_eq!(bitmap_consumed, 0);
    imported.put_data(PcShort, &group, &mut bitmap_consumed, &mut ps).unwrap();
    assert_eq!(bitmap_consumed, group.len());
    imported.close().unwrap();
    let mut copy = [0; 52];
    assert_eq!(imported.get_data(4, &mut 0, &mut Some(PcShort), &mut copy), Ok(52));
    assert_eq!(copy, group);
    assert_eq!(imported.draw_segment(4, &mut ps), Err(GpiError::INVALID_HANDLE));
}

#[test]
fn raw_segment_edits_cross_and_restore_the_header_boundary() {
    use dcpu32_gpi::segments::{Element, SegmentAttr, SegmentByteEdit, SegmentStore};
    let mut overwrite = [0; 24];
    let mut truncate = [0; 24];
    let mut restore = [0; 24];
    let mut copied = [0; 24];
    let mut out = [0; 6];
    let mut store = SegmentStore::new();
    store.open(7).unwrap();
    store.record(Element::Label(12)).unwrap();
    store.set_segment_offset(-2).unwrap();
    store.edit_segment_bytes(SegmentByteEdit::Write(&[2, 0, 0xd3]), &mut Some(&mut overwrite)).unwrap();
    assert_eq!(store.segment_attr(7, SegmentAttr::Chained), Ok(false));
    assert_eq!(store.native_segment_length(7), Ok(6));
    store.close().unwrap();
    assert_eq!(store.get_data(7, &mut 0, &mut None, &mut out), Ok(6));
    assert_eq!(out, [0xd3, 4, 12, 0, 0, 0]);

    store.set_segment_attr(7, SegmentAttr::Visible, false).unwrap();
    store.open(8).unwrap();
    store.record(Element::Label(1)).unwrap();
    store.close().unwrap();
    assert_eq!(store.move_segment_bytes((7, -6), (8, 0), 6, &mut Some(&mut copied)), Ok(6));
    assert_eq!(store.get_data(8, &mut 0, &mut None, &mut out), Ok(6));
    assert_eq!(out, [7, 0, 0, 0, 0, 0]);

    store.open(7).unwrap();
    store.set_segment_offset(-2).unwrap();
    store.edit_segment_bytes(SegmentByteEdit::Delete(8), &mut Some(&mut truncate)).unwrap();
    assert_eq!(store.native_segment_length(7), Ok(-2));
    assert_eq!(store.set_segment_offset(-1), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(store.record(Element::Label(1)), Err(GpiError::INVALID_PARAMETER));
    store.close().unwrap();
    assert_eq!(store.get_data(7, &mut 0, &mut None, &mut out), Err(GpiError::INVALID_PARAMETER));
    store.open(7).unwrap();
    store.set_segment_offset(-2).unwrap();
    store.edit_segment_bytes(SegmentByteEdit::Insert(&[6, 0]), &mut Some(&mut restore)).unwrap();
    assert_eq!(store.native_segment_length(7), Ok(0));
    assert_eq!(store.segment_attr(7, SegmentAttr::Chained), Ok(true));
    store.record(Element::Label(99)).unwrap();
}

#[test]
fn element_brackets_edit_and_transfer_as_single_elements() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort,
        segments::{Element, ElementStorage, SegmentAttr, SegmentStore},
    };
    let mut group = [Element::Label(0); 2];
    let mut trailing = [Element::Label(0); 1];
    let mut exported = [0; 35];
    let mut surface = [0; 32];
    let mut ps = Gpi::new(&mut surface, 8, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    let mut storage = ElementStorage { elements: Some(&mut group) };
    assert!(store.begin_element(-7, b"line", &mut storage).is_err());
    store.open(1).unwrap();
    store.begin_element(-7, b"line", &mut storage).unwrap();
    assert!(store.query_element_info().is_err());
    assert!(store.begin_element(0, b"", &mut storage).is_err());
    assert!(store.set_element_pointer(0).is_err());
    assert!(store.record(Element::Label(12)).is_err());
    store.move_to(&mut ps, Point::new(1, 1)).unwrap();
    store.line_to(&mut ps, Point::new(5, 1)).unwrap();
    assert_eq!(store.record(Element::Comment(b"full")), Err(GpiError::CAPACITY));
    store.end_element().unwrap();
    assert_eq!(store.element_pointer(), 1);
    assert_eq!(store.query_element_info(), Ok((-7, &b"line"[..], 20)));
    let mut interior = [0; 4];
    assert_eq!(store.query_element_bytes(8, &mut interior), Ok(4));
    assert_eq!(interior, [0, 0, 0x81, 8]);
    store.begin_element(8, b"", &mut ElementStorage { elements: Some(&mut trailing) }).unwrap();
    store.record(Element::Comment(b"!")).unwrap();
    store.close().unwrap();
    assert_eq!(store.element_count(1), Ok(2));
    assert_eq!(store.segment_data_len(1), Ok(43));
    let mut native = [0; 43];
    assert_eq!(store.get_data(1, &mut 0, &mut None, &mut native), Ok(43));
    let mut offset = 0;
    for window in exported.chunks_mut(7) {
        assert_eq!(store.get_data(1, &mut offset, &mut Some(PcShort), window), Ok(window.len()));
    }
    assert_eq!(&exported[..10], &[0xd2, 8, 249, 255, 255, 255, b'l', b'i', b'n', b'e']);
    assert_eq!(&exported[22..24], &[0x49, 0]);
    assert_eq!(&exported[24..], &[0xd2, 4, 8, 0, 0, 0, 1, 1, b'!', 0x49, 0]);
    store.open(2).unwrap();
    let mut consumed = 99;
    store.put_data(PcShort, &exported[..23], &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, 0);
    store.put_data(PcShort, &exported, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, exported.len());
    assert_eq!(store.element_count(2), Ok(2));
    store.set_element_pointer(1).unwrap();
    assert_eq!(store.query_element_info(), Ok((-7, &b"line"[..], 20)));
    store.close().unwrap();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pel_at(Point::new(3, 1)), Ok(Rgb::WHITE));
    store.open(2).unwrap();
    store.set_element_pointer(1).unwrap();
    store.delete_element().unwrap();
    store.close().unwrap();
    assert_eq!(store.element_count(2), Ok(1));
    assert_eq!(store.segment_data_len(2), Ok(11));
    ps.erase();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pel_at(Point::new(3, 1)), Ok(Rgb::BLACK));
}

#[test]
fn grouped_segment_calls_round_trip_with_matrix_and_cycle_checks() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort,
        segments::{Element, ElementStorage, SegmentAttr, SegmentStore},
        transform::{MatrixLf, MatrixMode},
    };
    let mut group = [Element::Label(0); 1];
    let mut exported = [0; 41];
    let mut standalone = [0; 36];
    let mut surface = [0; 8];
    let mut ps = Gpi::new(&mut surface, 8, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let mut shift = MatrixLf::IDENTITY.0;
    shift[6] = 1;
    ps.set_model_transform(&shift, MatrixMode::Replace).unwrap();
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.open(1).unwrap();
    store.set_tag(&mut ps, 57).unwrap();
    store.record(Element::Pel(Point::new(2, 0))).unwrap();
    store.close().unwrap();
    store.set_segment_attr(1, SegmentAttr::Chained, false).unwrap();
    store.open(2).unwrap();
    store.begin_element(1, b"child", &mut ElementStorage { elements: Some(&mut group) }).unwrap();
    store.record_segment_call(1, &shift, MatrixMode::Add, &mut ps).unwrap();
    store.end_element().unwrap();
    store.close().unwrap();
    store.draw_segment(2, &mut ps).unwrap();
    let expected = ps.pixels().to_vec();
    assert_eq!(expected, [0, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(store.get_data(2, &mut 0, &mut Some(PcShort), &mut exported), Ok(41));
    assert_eq!(&exported[11..29], &[0x64, 16, 0, 1, 0xcc, 0x0c, 0, 1, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0]);
    assert_eq!(&exported[29..], &[0x07, 6, 0, 0, 1, 0, 0, 0, 0x3f, 0, 0x49, 0]);
    store.open(3).unwrap();
    let mut consumed = 0;
    store.put_data(PcShort, &exported, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, exported.len());
    assert_eq!(store.query_element_info(), Ok((1, &b"child"[..], 40)));
    store.close().unwrap();
    ps.erase();
    store.draw_segment(3, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected);
    assert_eq!(ps.model_transform(), MatrixLf(shift));
    let mut hits = [[-1; 2]; 2];
    assert_eq!(store.correlate_segment(3, 1, Point::new(4, 0), 1, 2, &mut hits, &mut ps), Ok(1));
    assert_eq!(hits, [[1, 57], [3, 0]]);
    store.open(4).unwrap();
    store.record_segment_call(1, &shift, MatrixMode::Add, &mut ps).unwrap();
    assert_eq!(store.query_element_info(), Ok((7, &[][..], 40)));
    store.close().unwrap();
    assert_eq!(store.get_data(4, &mut 0, &mut Some(PcShort), &mut standalone), Ok(36));
    assert_eq!(&standalone[..6], &[0xd2, 4, 7, 0, 0, 0]);
    assert_eq!(&standalone[6..], &exported[11..]);
    store.open(1).unwrap();
    assert!(store.record_segment_call(3, &MatrixLf::IDENTITY.0, MatrixMode::Replace, &mut ps).is_err());
    store.close().unwrap();
    assert_eq!(store.element_count(1), Ok(2));
}

#[test]
fn retained_model_transform_round_trips_as_gstm() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort,
        segments::{DrawMode, SegmentAttr, SegmentStore},
        transform::{MatrixLf, MatrixMode},
    };
    let mut surface = [0; 36];
    let mut ps = Gpi::new(&mut surface, 12, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
    let mut shift = MatrixLf::IDENTITY.0;
    shift[6] = 3;
    store.open(1).unwrap();
    store.set_model_transform(&mut ps, &shift[..7], MatrixMode::Replace).unwrap();
    assert_eq!(ps.model_transform(), MatrixLf(shift));
    store.move_to(&mut ps, Point::new(1, 0)).unwrap();
    store.line_to(&mut ps, Point::new(2, 0)).unwrap();
    store.set_model_transform(&mut ps, &[2 << 16], MatrixMode::Add).unwrap();
    store.move_to(&mut ps, Point::new(0, 1)).unwrap();
    store.line_to(&mut ps, Point::new(1, 1)).unwrap();
    shift[6] = 1;
    store.set_model_transform(&mut ps, &shift, MatrixMode::Preempt).unwrap();
    store.move_to(&mut ps, Point::new(0, 2)).unwrap();
    store.line_to(&mut ps, Point::new(1, 2)).unwrap();
    store.close().unwrap();
    ps.set_model_transform(&[], MatrixMode::Replace).unwrap();
    let expected = ps.pixels().to_vec();
    for (y, ink) in [4..=5, 6..=8, 8..=10].into_iter().enumerate() {
        for x in 0..12 {
            let color = if ink.contains(&x) { Rgb::WHITE } else { Rgb::BLACK };
            assert_eq!(ps.pel_at(Point::new(x, y as i32)), Ok(color), "pixel ({x}, {y})");
        }
    }

    ps.erase();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected);
    assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);

    let mut stream = [0; 90];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut stream), Ok(90));
    for (start, flag) in [(0, 3), (30, 1), (60, 2)] {
        assert_eq!(&stream[start..start + 6], &[0x24, 16, 0, flag, 0xcc, 0x0c]);
    }
    store.set_draw_mode(DrawMode::Retain).unwrap();
    store.open(2).unwrap();
    ps.erase();
    let mut consumed = 0;
    store.put_data(PcShort, &stream, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, stream.len());
    assert!(ps.pixels().iter().all(|&pixel| pixel == 0));
    assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);
    store.close().unwrap();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected);
    assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);
}

#[test]
fn preserved_model_attributes_round_trip_and_stop_at_segment_frames() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcLong, segments::{SegmentAttr, SegmentStore},
        transform::{MatrixLf, MatrixMode::Replace}, AM_NOPRESERVE, AM_PRESERVE,
    };
    let mut surface = [0; 18];
    let mut ps = Gpi::new(&mut surface, 9, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let shift = |x| {
        let mut matrix = MatrixLf::IDENTITY.0;
        matrix[6] = x;
        matrix
    };
    assert_eq!(ps.attr_mode(), AM_NOPRESERVE);
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    ps.set_model_transform(&shift(1), Replace).unwrap();
    assert!(ps.pop_attributes(2).is_err());
    assert_eq!(ps.model_transform(), MatrixLf(shift(1)));
    let mut stream = [0; 104];
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    store.set_model_transform(&mut ps, &shift(3), Replace).unwrap();
    store.set_model_transform(&mut ps, &shift(5), Replace).unwrap();
    store.move_to(&mut ps, Point::new(0, 0)).unwrap();
    store.line_to(&mut ps, Point::new(2, 0)).unwrap();
    store.pop_attributes(&mut ps, 2).unwrap();
    store.move_to(&mut ps, Point::new(0, 1)).unwrap();
    store.line_to(&mut ps, Point::new(2, 1)).unwrap();
    store.close().unwrap();
    assert_eq!(ps.model_transform(), MatrixLf(shift(1)));
    assert_eq!(store.get_data(1, &mut 0, &mut None, &mut stream), Ok(104));
    assert_eq!((stream[0], stream[30]), (0x64, 0x64));
    assert_eq!(&stream[80..84], &[0x3f, 0, 0x3f, 0]);

    ps.set_attr_mode(AM_NOPRESERVE).unwrap();
    store.open(2).unwrap();
    let mut consumed = 0;
    store.put_data(PcLong, &stream, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, stream.len());
    store.close().unwrap();
    let frame = [0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 0];
    for id in [1, 2] {
        ps.erase();
        store.draw_segment(id, &mut ps).unwrap();
        assert_eq!(ps.pixels(), frame);
        assert_eq!(ps.model_transform(), MatrixLf(shift(1)));
    }

    store.open(3).unwrap();
    store.pop_attributes(&mut ps, 1).unwrap();
    store.close().unwrap();
    store.set_segment_attr(3, SegmentAttr::Chained, false).unwrap();
    store.open(4).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    store.set_model_transform(&mut ps, &shift(7), Replace).unwrap();
    store.record_segment_call(3, &[], Replace, &mut ps).unwrap();
    store.close().unwrap();
    assert_eq!(store.draw_segment(4, &mut ps), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.model_transform(), MatrixLf(shift(1)));
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);
    assert!(ps.pop_attributes(1).is_err());
}

#[test]
fn preserved_paint_round_trips_with_model_and_restores_called_segments() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcLong, segments::{SegmentAttr, SegmentStore},
        transform::{MatrixLf, MatrixMode::Replace}, AM_PRESERVE,
    };
    let mut surface = [0; 8];
    let mut ps = Gpi::new(&mut surface, 4, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_background(-1).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    let mut matrix = MatrixLf::IDENTITY.0;
    matrix[6] = 1;
    let mut store = SegmentStore::new();
    let mut stream = [0; 96];
    store.open(1).unwrap();
    store.set_color(&mut ps, -1, false).unwrap();
    store.set_color(&mut ps, -2, true).unwrap();
    store.set_mix(&mut ps, 4, false).unwrap();
    store.set_mix(&mut ps, 2, true).unwrap();
    store.set_model_transform(&mut ps, &matrix, Replace).unwrap();
    store.move_to(&mut ps, Point::new(0, 0)).unwrap();
    store.line_to(&mut ps, Point::new(2, 0)).unwrap();
    store.pop_attributes(&mut ps, 5).unwrap();
    store.move_to(&mut ps, Point::new(0, 1)).unwrap();
    store.line_to(&mut ps, Point::new(2, 1)).unwrap();
    store.close().unwrap();
    assert_eq!(store.get_data(1, &mut 0, &mut None, &mut stream), Ok(96));
    assert_eq!(&stream[..16], &[0xe6, 4, 1, 1, 0, 0, 0xe7, 4, 1, 2, 0, 0, 0x4c, 4, 0x4d, 2]);
    assert_eq!(stream[16], 0x64);
    assert_eq!(&stream[66..76], &[0x3f, 0].repeat(5));

    store.open(2).unwrap();
    let mut consumed = 0;
    store.put_data(PcLong, &stream, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, stream.len());
    store.close().unwrap();
    for id in [1, 2] {
        ps.erase();
        store.draw_segment(id, &mut ps).unwrap();
        assert_eq!(ps.pixels(), &[1, 1, 1, 0, 0, 0, 0, 0]);
        assert_eq!((ps.foreground(), ps.background()), (-2, -1));
        assert_eq!((ps.mix(), ps.back_mix()), (MixMode::Overwrite, MixMode::Leave));
        assert_eq!(ps.model_transform(), MatrixLf::IDENTITY);
    }

    store.open(3).unwrap();
    store.set_color(&mut ps, -1, false).unwrap();
    store.set_mix(&mut ps, 4, false).unwrap();
    store.close().unwrap();
    store.set_segment_attr(3, SegmentAttr::Chained, false).unwrap();
    store.open(4).unwrap();
    store.record_segment_call(3, &[], Replace, &mut ps).unwrap();
    store.move_to(&mut ps, Point::new(0, 0)).unwrap();
    store.line_to(&mut ps, Point::new(2, 0)).unwrap();
    store.close().unwrap();
    store.draw_segment(4, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 1, 0, 1, 1, 1, 0]);
    store.call_segment_matrix(3, &[], Replace, &mut ps).unwrap();
    assert_eq!((ps.foreground(), ps.mix()), (-2, MixMode::Overwrite));
    assert!(ps.pop_attributes(1).is_err());
}

#[test]
fn preserved_shape_orders_convert_and_restore_before_the_following_arc() {
    use dcpu32_gpi::{
        arc::ArcParams,
        metafile::{CoordinateFormat::PcShort, Metafile},
        segments::SegmentStore,
        LineStyle, AM_PRESERVE,
    };
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    let mut store = SegmentStore::new();
    let wide_ellipse = ArcParams { p: 2, q: 1, r: 0, s: 0 };
    let mut stream = [0; 24];
    store.open(1).unwrap();
    store.set_line_type(&mut ps, 8).unwrap();
    store.set_marker_symbol(&mut ps, 9).unwrap();
    store.set_marker_set(&mut ps, 0).unwrap();
    store.set_arc_params(&mut ps, wide_ellipse).unwrap();
    store.pop_attributes(&mut ps, 4).unwrap();
    store.close().unwrap();
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut stream), Ok(24));
    assert_eq!(&stream[..16], &[0x58, 8, 0x69, 9, 0x7c, 0, 0x62, 8, 2, 0, 1, 0, 0, 0, 0, 0]);
    assert_eq!(&stream[16..], &[0x3f, 0, 0x3f, 0, 0x3f, 0, 0x3f, 0]);
    store.open(2).unwrap();
    let mut consumed = 0;
    store.put_data(PcShort, &stream, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, stream.len());
    store.close().unwrap();
    for id in [1, 2] {
        store.draw_segment(id, &mut ps).unwrap();
        assert_eq!((ps.line_style(), ps.query_marker(), ps.marker_set()), (LineStyle::Solid, 0, 0));
        assert_eq!(ps.arc_params(), ArcParams::CIRCLE);
    }

    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, &[]);
    append_met_field(&mut bytes, 0xa8bb, &[]);
    append_met_field(&mut bytes, 0xeebb, &[0x62, 16, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x3f, 0]);
    let mut partial_arc = [0; 22];
    partial_arc[..2].copy_from_slice(&[0xa3, 20]);
    partial_arc[2..6].copy_from_slice(&(i32::MAX - 1).to_le_bytes());
    partial_arc[10..14].copy_from_slice(&(1i32 << 16).to_le_bytes());
    append_met_field(&mut bytes, 0xeebb, &partial_arc);
    append_met_field(&mut bytes, 0xa9bb, &[]);
    append_met_field(&mut bytes, 0xa9a8, &[]);
    Metafile::load(&mut bytes).unwrap().play(&mut ps, &mut [0; 42]).unwrap();
    assert_eq!(ps.position(), Point::new(i32::MAX, 0));
    assert_eq!(ps.arc_params(), ArcParams::CIRCLE);
}

#[test]
fn preserved_position_round_trips_and_restores_before_relative_drawing() {
    use dcpu32_gpi::{
        metafile::{CoordinateFormat::PcShort, Metafile},
        segments::SegmentStore,
        AM_NOPRESERVE, AM_PRESERVE,
    };
    let mut surface = [0; 5];
    let mut ps = Gpi::new(&mut surface, 5, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let mut store = SegmentStore::new();
    let mut stream = [0; 26];
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    store.open(1).unwrap();
    store.move_to(&mut ps, Point::new(1, 0)).unwrap();
    store.set_current_position(&mut ps, Point::new(7, 0)).unwrap();
    store.move_to(&mut ps, Point::new(9, 0)).unwrap();
    store.pop_attributes(&mut ps, 1).unwrap();
    store.line_to(&mut ps, Point::new(4, 0)).unwrap();
    store.close().unwrap();
    assert_eq!(ps.position(), Point::default());
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut stream), Ok(26));
    assert_eq!(stream, [
        0x21, 4, 1, 0, 0, 0, 0x61, 4, 7, 0, 0, 0, 0x21, 4, 9, 0, 0, 0,
        0x3f, 0, 0x81, 4, 4, 0, 0, 0,
    ]);

    ps.set_attr_mode(AM_NOPRESERVE).unwrap();
    store.open(2).unwrap();
    let mut consumed = 0;
    store.put_data(PcShort, &stream, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, stream.len());
    store.close().unwrap();
    for id in [1, 2] {
        ps.erase();
        store.draw_segment(id, &mut ps).unwrap();
        assert_eq!(ps.pixels(), &[0, 1, 1, 1, 1]);
        assert_eq!(ps.position(), Point::new(4, 0));
    }

    let mut bytes = Vec::new();
    append_met_field(&mut bytes, 0xa8a8, &[]);
    append_met_field(&mut bytes, 0xa8bb, &[]);
    append_met_field(&mut bytes, 0xeebb, &[
        0x61, 8, 0xff, 0xff, 0xff, 0x7f, 0, 0, 0, 0, 0x3f, 0, 0xa1, 2, 1, 0,
    ]);
    append_met_field(&mut bytes, 0xa9bb, &[]);
    append_met_field(&mut bytes, 0xa9a8, &[]);
    let file = Metafile::load(&mut bytes).unwrap();
    ps.erase();
    ps.set_position(Point::new(1, 0)).unwrap();
    file.play(&mut ps, &mut [0; 16]).unwrap();
    assert_eq!(ps.position(), Point::new(2, 0));
    assert_eq!(ps.pixels(), &[0, 1, 1, 0, 0]);
    assert!(ps.pop_attributes(1).is_err());
}

#[test]
fn ega_builtin_patterns_match_os2_masks_and_reference_point() {
    use dcpu32_gpi::{bitmap::BitmapInfo, device::PU_PELS, segments::SegmentStore};
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut surface = [0; 16 * 16];
    let mut raster = [0; 8 * 16];
    let mut palette = [Rgb::BLACK; 16];
    let mut ps = Gpi::new_memory(&mut surface, 16, 16, &colors).unwrap();
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 16, height: 16, bits: 4 }, None, &mut raster, &mut palette,
    ).unwrap());
    ps.set_ps(&mut SegmentStore::new(), Point::default(), PU_PELS).unwrap();
    ps.set_bitmap(&mut bitmap).unwrap();
    ps.set_foreground(-2).unwrap();

    // Sampled from OS/2 4.99. Each byte is one row, starting at device Y = 0.
    let masks = [
        0xffff_ffff_ffff_ffffu64, 0xffff_ffdd_ffff_ff77,
        0xffdd_ff77_ffdd_ff77, 0xdd77_dd77_dd77_dd77,
        0xaadd_aa77_aadd_aa77, 0x55aa_55aa_55aa_55aa,
        0x5522_5588_5522_5588, 0x2288_2288_2288_2288,
        0x0022_0088_0022_0088, 0x8888_8888_8888_8888,
        0x0000_00ff_0000_00ff, 0x4422_1188_4422_1188,
        0x6018_0681_6018_0681, 0x2244_8811_2244_8811,
        0x0618_6081_0618_6081, 0,
        u64::MAX, 0xaa55_aa55_aa55_aa55,
    ];
    let unshifted = (0u8..).zip(masks).chain([(64, 0), (18, u64::MAX)])
        .map(|(symbol, mask)| (symbol, Point::default(), mask));
    let shifted = (9u8..).zip([
        0x1111_1111_1111_1111, 0x00ff_0000_00ff_0000,
        0x2211_8844_2211_8844, 0xc030_0c03_c030_0c03,
    ]).map(|(symbol, mask)| (symbol, Point::new(3, 2), mask));
    for (symbol, origin, mask) in unshifted.chain(shifted) {
        ps.erase();
        ps.set_pattern(symbol).unwrap();
        ps.set_pattern_ref_point(origin).unwrap();
        ps.set_position(Point::default()).unwrap();
        ps.draw_box(Point::new(16, 16), BoxStyle::Fill).unwrap();
        let rows = mask.to_be_bytes();
        for y in 0..16 {
            for x in 0..16 {
                let ink = rows[(y % 8) as usize] & (0x80 >> (x % 8)) != 0;
                let expected = if ink { Rgb::WHITE } else { Rgb::BLACK };
                assert_eq!(ps.pel_at(Point::new(x, y)), Ok(expected), "{symbol} at {origin:?}, {x},{y}");
            }
        }
    }
}

#[test]
fn ega_tagged_bitmaps_repeat_the_lower_left_eight_pels_with_padding() {
    use dcpu32_gpi::{bitmap::BitmapInfo, device::PU_PELS, segments::SegmentStore};
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut surface = [0; 16 * 16];
    let mut target_raster = [0; 8 * 16];
    let mut target_palette = [Rgb::BLACK; 16];
    let mut small_raster = [0; 8];
    let mut small_palette = [Rgb::BLACK; 2];
    let mut large_raster = [0; 36];
    let mut large_palette = [Rgb::BLACK; 2];
    let mut large_bits = [0; 36];
    large_bits[0] = 0x80;
    large_bits[1] = 0x80;
    large_bits[28] = 0x01;
    large_bits[32] = 0x80;
    let mut ps = Gpi::new_memory(&mut surface, 16, 16, &colors).unwrap();
    let small = ps.create_bitmap(
        BitmapInfo { width: 3, height: 2, bits: 1 },
        Some((&[0xa0, 0, 0, 0, 0x60, 0, 0, 0], &colors)), &mut small_raster, &mut small_palette,
    ).unwrap();
    let large = ps.create_bitmap(
        BitmapInfo { width: 10, height: 9, bits: 1 },
        Some((&large_bits, &colors)), &mut large_raster, &mut large_palette,
    ).unwrap();
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 16, height: 16, bits: 4 }, None, &mut target_raster, &mut target_palette,
    ).unwrap());
    ps.set_ps(&mut SegmentStore::new(), Point::default(), PU_PELS).unwrap();
    ps.set_bitmap(&mut bitmap).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_bitmap_id(1, &small).unwrap();
    ps.set_bitmap_id(2, &large).unwrap();
    let origin = Point::new(1, 3);
    ps.set_pattern_ref_point(origin).unwrap();
    for (id, rows) in [
        (1, [0xa0, 0x60, 0, 0, 0, 0, 0, 0]),
        (2, [0x80, 0, 0, 0, 0, 0, 0, 0x01]),
    ] {
        ps.erase();
        ps.set_pattern_set(id).unwrap();
        ps.set_position(Point::default()).unwrap();
        ps.draw_box(Point::new(16, 16), BoxStyle::Fill).unwrap();
        for y in 0i32..16 {
            for x in 0i32..16 {
                let bit = 0x80 >> (x - origin.x).rem_euclid(8);
                let ink = rows[(y - origin.y).rem_euclid(8) as usize] & bit != 0;
                let expected = if ink { Rgb::WHITE } else { Rgb::BLACK };
                assert_eq!(ps.pel_at(Point::new(x, y)), Ok(expected), "{id} at {x},{y}");
            }
        }
    }
}

#[test]
fn preserved_pattern_orders_restore_the_bitmap_and_hatch_origin_after_import() {
    use dcpu32_gpi::{
        bitmap::{Bitmap, BitmapInfo}, metafile::CoordinateFormat::PcShort,
        segments::SegmentStore, BoxStyle, AM_PRESERVE,
    };
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let bitmap = Bitmap::new(BitmapInfo { width: 1, height: 1, bits: 1 }, &palette, &[0x80, 0, 0, 0]).unwrap();
    let mut surface = [0; 16];
    let mut ps = Gpi::new(&mut surface, 8, 2, &palette).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_bitmap_id(2, &bitmap).unwrap();
    ps.set_pattern_set(2).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    ps.set_pattern_set(0).unwrap();
    assert!(ps.delete_set_id(2).is_err());
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.pattern_set(), 2);

    let mut store = SegmentStore::new();
    let mut stream = [0; 96];
    store.open(1).unwrap();
    store.set_pattern_set(&mut ps, 0).unwrap();
    store.set_pattern(&mut ps, 9).unwrap();
    store.set_pattern_ref_point(&mut ps, Point::new(-3, 0)).unwrap();
    store.move_to(&mut ps, Point::new(0, 0)).unwrap();
    store.rounded_box(&mut ps, Point::new(8, 1), Point::default(), BoxStyle::Fill).unwrap();
    store.pop_attributes(&mut ps, 3).unwrap();
    store.move_to(&mut ps, Point::new(0, 1)).unwrap();
    store.rounded_box(&mut ps, Point::new(8, 2), Point::default(), BoxStyle::Fill).unwrap();
    store.close().unwrap();
    let len = store.get_data(1, &mut 0, &mut Some(PcShort), &mut stream).unwrap();
    assert_eq!(&stream[..12], &[0x48, 0, 0x09, 9, 0xe0, 6, 0, 0, 0xfd, 0xff, 0, 0]);

    store.open(2).unwrap();
    let mut consumed = 0;
    store.put_data(PcShort, &stream[..len], &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, len);
    store.close().unwrap();
    for id in [1, 2] {
        ps.erase();
        store.draw_segment(id, &mut ps).unwrap();
        assert_eq!(ps.pixels(), &[1, 1, 1, 1, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0, 0]);
        assert_eq!((ps.pattern_set(), ps.pattern(), ps.pattern_ref_point()), (2, 0, Point::default()));
        assert!(ps.pop_attributes(1).is_err());
    }
}

#[test]
fn preserved_line_attributes_convert_and_restore_stroke_geometry() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcShort, S370Short}, segments::SegmentStore,
        LineAttribute::{CosmeticWidth, End, GeometricWidth, Join}, AM_NOPRESERVE, AM_PRESERVE,
    };
    let mut surface = [0; 14 * 9];
    let mut ps = Gpi::new(&mut surface, 14, 9, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    let stroke = |ps: &mut Gpi<'_>| {
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(4, 4)).unwrap();
        ps.line(Point::new(9, 4)).unwrap();
        ps.end_path().unwrap();
        ps.stroke_path(1, 0).unwrap();
    };
    let mut stream = [0; 13];
    let mut big_endian = [0; 13];
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    assert!(store.set_line_attribute(&mut ps, CosmeticWidth((1 << 15) + 1)).is_err());
    assert_eq!(store.element_pointer(), 0);
    for attr in [CosmeticWidth(1 << 15), GeometricWidth(4), End(2), Join(3)] {
        store.set_line_attribute(&mut ps, attr).unwrap();
    }
    store.close().unwrap();
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut stream), Ok(13));
    assert_eq!(stream, [0x51, 2, 0x80, 0, 0x55, 3, 0, 4, 0, 0x5a, 2, 0x5b, 3]);
    assert_eq!(store.get_data(1, &mut 0, &mut Some(S370Short), &mut big_endian), Ok(13));
    assert_eq!(big_endian, [0x51, 2, 0, 0x80, 0x55, 3, 0, 0, 4, 0x5a, 2, 0x5b, 3]);
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!((ps.line_width(), ps.line_width_geom(), ps.line_end(), ps.line_join()), (1 << 15, 4, 2, 3));
    stroke(&mut ps);
    assert_eq!(ps.pel_at(Point::new(2, 4)), Ok(Rgb::WHITE));

    ps.set_attr_mode(AM_NOPRESERVE).unwrap();
    for attr in [CosmeticWidth(0), GeometricWidth(1), End(0), Join(0)] {
        ps.set_line_attribute(attr).unwrap();
    }
    store.open(2).unwrap();
    let mut consumed = 0;
    // Files and retained segments written by older builds include a reserved byte.
    let legacy = [0x51, 2, 0, 0x80, 0x55, 4, 0, 0, 0, 4, 0x5a, 2, 0x5b, 3];
    store.put_data(S370Short, &legacy, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, legacy.len());
    store.pop_attributes(&mut ps, 4).unwrap();
    store.close().unwrap();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!((ps.line_width(), ps.line_width_geom(), ps.line_end(), ps.line_join()), (1 << 16, 1, 3, 1));
    ps.erase();
    stroke(&mut ps);
    assert_eq!(ps.pel_at(Point::new(2, 4)), Ok(Rgb::BLACK));

    ps.set_attr_mode(AM_PRESERVE).unwrap();
    let mut bundle = [0; 26];
    bundle[12..16].copy_from_slice(&(1i32 << 15).to_le_bytes());
    bundle[16..20].copy_from_slice(&9i32.to_le_bytes());
    ps.set_attrs(1, 0x30, 0, &bundle).unwrap();
    ps.pop_attributes(1).unwrap();
    assert_eq!((ps.line_width(), ps.line_width_geom()), (1 << 16, 9));
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.line_width_geom(), 1);
}

#[test]
fn retained_line_and_marker_attributes_survive_goca_export() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort,
        segments::{SegmentAttr, SegmentStore},
        LineStyle,
    };
    let mut surface = [0; 28 * 16];
    let mut ps = Gpi::new(&mut surface, 28, 16, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let start = Point::new(2, 2);
    let end = Point::new(12, 2);
    let dot = Point::new(12, 8);
    let blank = Point::new(22, 8);
    let mut data = [0; 32];
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.open(1).unwrap();
    store.set_line_type(&mut ps, 1).unwrap();
    store.move_to(&mut ps, start).unwrap();
    store.line_to(&mut ps, end).unwrap();
    let pointer = store.element_pointer();
    assert_eq!(store.set_marker_set(&mut ps, 254), Err(GpiError::INVALID_HANDLE));
    assert_eq!(store.element_pointer(), pointer);
    store.set_marker_set(&mut ps, 0).unwrap();
    store.set_marker_symbol(&mut ps, 9).unwrap();
    store.marker(&mut ps, dot).unwrap();
    store.set_marker_symbol(&mut ps, 64).unwrap();
    store.marker(&mut ps, blank).unwrap();
    store.close().unwrap();
    assert_eq!((ps.line_style(), ps.query_marker()), (LineStyle::Solid, 0));
    store.draw_segment(1, &mut ps).unwrap();
    let expected = ps.pixels().to_vec();
    assert_eq!(ps.pel_at(dot), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(blank), Ok(Rgb::BLACK));
    assert!((start.x..end.x).any(|x| ps.pel_at(Point::new(x, start.y)) == Ok(Rgb::BLACK)));
    assert_eq!((ps.line_style(), ps.query_marker()), (LineStyle::Dot, 64));
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut data), Ok(32));
    assert_eq!(&data[..2], &[0x18, 1]);
    assert_eq!(&data[14..18], &[0x3c, 0, 0x29, 9]);
    assert_eq!(&data[24..26], &[0x29, 64]);
    ps.erase();
    ps.set_line_style(LineStyle::Solid).unwrap();
    ps.set_marker(0).unwrap();
    store.put_data(PcShort, &data, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected);
}

#[test]
fn retained_mix_orders_affect_the_following_primitives() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort,
        segments::{SegmentAttr, SegmentStore},
    };
    let mut surface = [0; 24 * 16];
    let mut ps = Gpi::new(&mut surface, 24, 16, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_background(-2).unwrap();
    ps.set_marker(64).unwrap();
    let mut bytes = [0; 22];
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    let line = Point::new(4, 2);
    let marker = Point::new(16, 8);
    ps.set_pel_at(line).unwrap();
    store.open(1).unwrap();
    store.set_mix(&mut ps, 4, false).unwrap();
    assert!(store.set_mix(&mut ps, -1, false).is_err());
    store.move_to(&mut ps, Point::new(2, 2)).unwrap();
    store.line_to(&mut ps, Point::new(7, 2)).unwrap();
    store.set_mix(&mut ps, 2, true).unwrap();
    store.marker(&mut ps, marker).unwrap();
    assert_eq!((ps.mix(), ps.back_mix()), (MixMode::Overwrite, MixMode::Leave));
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pel_at(line), Ok(Rgb::BLACK));
    assert_eq!(ps.pel_at(marker), Ok(Rgb::WHITE));
    assert_eq!((ps.mix(), ps.back_mix()), (MixMode::Xor, MixMode::Overwrite));
    let expected = ps.pixels().to_vec();
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut bytes), Ok(22));
    assert_eq!(&bytes[..2], &[0x0c, 4]);
    assert_eq!(&bytes[14..16], &[0x0d, 2]);
    ps.set_mix(MixMode::Overwrite).unwrap();
    ps.set_back_mix(0);
    ps.set_background(-1).unwrap();
    ps.erase();
    ps.set_background(-2).unwrap();
    ps.set_pel_at(line).unwrap();
    store.put_data(PcShort, &bytes, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected);
}

#[test]
fn dynamic_replay_forces_xor_and_transparent_background_inside_a_raw_element() {
    use dcpu32_gpi::segments::{GraphicsElement, SegmentStore};
    let mut surface = [0; 24 * 16];
    let mut ps = Gpi::new(&mut surface, 24, 16, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_background(-2).unwrap();
    ps.set_back_mix(2);
    ps.set_marker(64).unwrap();
    let line = Point::new(4, 2);
    let marker = Point::new(16, 8);
    ps.set_pel_at(line).unwrap();
    let original = ps.pixels().to_vec();
    let raw = GraphicsElement {
        kind: 1,
        description: b"",
        orders: &[0x0c, 2, 0x21, 4, 2, 0, 2, 0, 0x81, 4, 7, 0, 2, 0,
                  0x0d, 2, 0xc2, 4, 16, 0, 8, 0],
        wide_coordinates: false,
    };
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    store.element(&raw, &mut ps).unwrap();
    store.close().unwrap();
    store.draw_dynamics(&mut ps).unwrap();
    assert_eq!(ps.pel_at(line), Ok(Rgb::BLACK));
    assert_eq!(ps.pel_at(Point::new(3, 2)), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(marker), Ok(Rgb::BLACK));
    assert_eq!((ps.mix(), ps.back_mix()), (MixMode::Overwrite, MixMode::Leave));
    ps.set_marker(64).unwrap();
    store.remove_dynamics(1, 1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), original);
}

#[test]
fn retained_colors_keep_their_order_and_special_values_after_export() {
    use dcpu32_gpi::{
        color::ColorFormat,
        metafile::CoordinateFormat::PcShort,
        segments::{SegmentAttr, SegmentStore},
    };
    let blue = Rgb::new(0x20, 0x80, 0xc0);
    let palette = [Rgb::BLACK, blue, Rgb::WHITE];
    let mut surface = [0; 24 * 16];
    let mut ps = Gpi::new(&mut surface, 24, 16, &palette).unwrap();
    ps.create_log_color_table(0, ColorFormat::Rgb, 0, &[]).unwrap();
    ps.set_back_mix(2);
    ps.set_marker(64).unwrap();
    let mut bytes = [0; 36];
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.open(1).unwrap();
    store.set_color(&mut ps, 0x2080c0, false).unwrap();
    assert_eq!(store.query_element_info(), Ok((0xa6, &[][..], 6)));
    store.move_to(&mut ps, Point::new(2, 2)).unwrap();
    store.line_to(&mut ps, Point::new(7, 2)).unwrap();
    store.set_color(&mut ps, -2, true).unwrap();
    assert!(store.set_color(&mut ps, -6, true).is_err());
    assert_eq!(store.query_element_info(), Ok((0xa7, &[][..], 6)));
    let marker = Point::new(16, 8);
    store.marker(&mut ps, marker).unwrap();
    store.set_color(&mut ps, -3, true).unwrap();
    store.close().unwrap();
    assert_eq!((ps.foreground(), ps.background()), (-3, -3));
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pel_at(Point::new(4, 2)), Ok(blue));
    assert_eq!(ps.pel_at(marker), Ok(Rgb::WHITE));
    assert_eq!((ps.foreground(), ps.background()), (0x2080c0, -3));
    let expected = ps.pixels().to_vec();
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut bytes), Ok(36));
    assert_eq!(&bytes[..6], &[0xa6, 4, 0, 0xc0, 0x80, 0x20]);
    assert_eq!(&bytes[18..24], &[0xa7, 4, 1, 2, 0, 0]);
    assert_eq!(&bytes[30..], &[0xa7, 4, 1, 3, 0, 0]);
    let mut legacy = bytes;
    legacy[20] = 0x40;
    legacy[32..34].copy_from_slice(&[0x80, 0]);
    for orders in [&bytes, &legacy] {
        ps.erase();
        ps.set_foreground(-3).unwrap();
        store.put_data(PcShort, orders, &mut 0, &mut ps).unwrap();
        assert_eq!(ps.pixels(), expected);
        assert_eq!((ps.foreground(), ps.background()), (0x2080c0, -3));
    }
}

#[test]
fn retained_rounded_boxes_round_trip_all_drawing_modes() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort,
        path::FillMode,
        segments::{SegmentAttr, SegmentStore},
    };
    let mut surface = [0; 28 * 24];
    let mut ps = Gpi::new(&mut surface, 28, 24, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let first = Point::new(4, 4);
    let diagonal = Point::new(24, 20);
    let axes = Point::new(12, 10);
    let center = Point::new(14, 12);
    for (style, flags) in [(BoxStyle::Frame, 0x20), (BoxStyle::Fill, 0x40), (BoxStyle::FrameFill, 0x60)] {
        ps.erase();
        ps.set_position(first).unwrap();
        ps.rounded_box(diagonal, axes, style).unwrap();
        assert_eq!(ps.pel_at(first), Ok(Rgb::BLACK));
        assert_eq!(ps.pel_at(center), Ok(if style == BoxStyle::Frame { Rgb::BLACK } else { Rgb::WHITE }));
        assert_eq!(ps.pel_at(Point::new(24, 12)), Ok(if style == BoxStyle::Fill { Rgb::BLACK } else { Rgb::WHITE }));
        let expected = ps.pixels().to_vec();
        assert_eq!(ps.position(), first);
        let mut bytes = [0; 12];
        let given = [0xc0, 14, flags, 0, 4, 0, 4, 0, 24, 0, 20, 0, 12, 0, 10, 0];
        let mut store = SegmentStore::new();
        store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
        ps.erase();
        store.open(1).unwrap();
        store.rounded_box(&mut ps, diagonal, axes, style).unwrap();
        assert_eq!(store.query_element_info(), Ok((0x80, &[][..], 20)));
        assert!(ps.pixels().iter().all(|&pel| pel == 0));
        store.close().unwrap();
        store.draw_segment(1, &mut ps).unwrap();
        assert_eq!(ps.pixels(), expected);
        assert_eq!(ps.position(), first);
        assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut bytes), Ok(12));
        assert_eq!(bytes, [0x80, 10, flags, 0, 24, 0, 20, 0, 12, 0, 10, 0]);
        ps.erase();
        store.put_data(PcShort, &bytes, &mut 0, &mut ps).unwrap();
        assert_eq!(ps.pixels(), expected);
        assert_eq!(ps.position(), first);

        ps.erase();
        ps.set_position(Point::new(2, 2)).unwrap();
        store.put_data(PcShort, &given, &mut 0, &mut ps).unwrap();
        assert_eq!(ps.pixels(), expected);
        assert_eq!(ps.position(), first);
    }
    ps.erase();
    ps.begin_area(FillMode::Winding, false).unwrap();
    assert!(ps.rounded_box(diagonal, axes, BoxStyle::Fill).is_err());
    ps.rounded_box(diagonal, axes, BoxStyle::Frame).unwrap();
    ps.end_area().unwrap();
    assert_eq!(ps.pel_at(first), Ok(Rgb::BLACK));
    assert_eq!(ps.pel_at(center), Ok(Rgb::WHITE));
    assert_eq!(ps.position(), first);
}

#[test]
fn retained_markers_survive_order_splitting_and_coordinate_conversion() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::PcShort,
        segments::{PointOrderStorage, SegmentAttr, SegmentStore},
    };
    let mut pixels = [0; 80 * 16];
    let mut ps = Gpi::new(&mut pixels, 80, 16, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_marker(9).unwrap();
    let single = Point::new(4, 4);
    let points: [Point; 33] = core::array::from_fn(|i| Point::new(4 + 2 * i as i32, 8));
    ps.marker(single).unwrap();
    ps.poly_marker(&points).unwrap();
    let expected = ps.pixels().to_vec();
    let mut buffer = [0; 268];
    let mut storage = PointOrderStorage { bytes: Some(&mut buffer) };
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    ps.erase();
    ps.set_position(Point::default()).unwrap();
    store.open(1).unwrap();
    store.marker(&mut ps, single).unwrap();
    assert_eq!(store.query_element_info(), Ok((0xc2, &[][..], 10)));
    store.poly_marker(&mut ps, &points, Some(&mut storage)).unwrap();
    assert_eq!(store.query_element_info(), Ok((0xc2, &[][..], 268)));
    assert_eq!(ps.position(), Point::default());
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected);
    assert_eq!(ps.position(), points[32]);
    let mut exported = [0; 142];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut exported), Ok(142));
    assert_eq!(&exported[..6], &[0xc2, 4, 4, 0, 4, 0]);
    assert_eq!(&exported[6..8], &[0xc2, 124]);
    assert_eq!(&exported[132..134], &[0xc2, 8]);
    ps.erase();
    store.put_data(PcShort, &exported, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.pixels(), expected);
    assert_eq!(ps.position(), points[32]);
    assert_eq!(ps.pel_at(single), Ok(Rgb::WHITE));
    assert!(points.into_iter().all(|p| ps.pel_at(p) == Ok(Rgb::WHITE)));
}

#[test]
fn retained_full_ellipses_round_trip_all_fill_modes() {
    use dcpu32_gpi::{
        arc::ArcParams,
        metafile::CoordinateFormat::PcShort,
        segments::{SegmentAttr, SegmentStore},
    };
    let mut surface = [0; 24 * 24];
    let mut ps = Gpi::new(&mut surface, 24, 24, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_arc_params(ArcParams { p: 6, q: 4, r: 0, s: 0 }).unwrap();
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    let center = Point::new(12, 12);
    for (style, code, size, bytes) in [
        (BoxStyle::Frame, 0x87, 6, &[0x87, 2, 0, 1][..]),
        (BoxStyle::Fill, 0x68, 10, &[0x68, 0xa0, 0x87, 2, 0, 1, 0x60, 0][..]),
        (BoxStyle::FrameFill, 0x68, 10, &[0x68, 0xe0, 0x87, 2, 0, 1, 0x60, 0][..]),
    ] {
        ps.erase();
        ps.set_position(center).unwrap();
        ps.full_arc(style, 1 << 16).unwrap();
        let expected = ps.pixels().to_vec();
        assert_eq!(
            ps.pel_at(center),
            Ok(if style == BoxStyle::Frame { Rgb::BLACK } else { Rgb::WHITE })
        );
        ps.erase();
        store.open(1).unwrap();
        store.full_arc(&mut ps, style, 1 << 16).unwrap();
        assert_eq!(store.query_element_info(), Ok((code, &[][..], size)));
        assert!(ps.pixels().iter().all(|&pel| pel == 0));
        store.close().unwrap();
        store.draw_segment(1, &mut ps).unwrap();
        assert_eq!(ps.pixels(), expected);
        assert_eq!(ps.position(), center);

        let mut exported = [0; 8];
        assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut exported), Ok(bytes.len()));
        assert_eq!(&exported[..bytes.len()], bytes);
        store.delete_segment(1).unwrap();
        ps.erase();
        store.put_data(PcShort, bytes, &mut 0, &mut ps).unwrap();
        assert_eq!(ps.pixels(), expected);
        assert_eq!(ps.position(), center);
    }
}

#[test]
fn partial_arc_orders_preserve_angles_and_continue_from_the_arc_end() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcLong, PcShort},
        segments::{GraphicsElement, SegmentAttr, SegmentStore},
    };
    let short = [
        0x22, 8, 6, 0, 4, 0, 0, 0, 0, 0,
        0xe3, 18, 1, 0, 1, 0, 8, 0, 7, 0, 0x80, 0,
        0, 0, 0, 0, 0, 0, 90, 0,
        0xa1, 2, 2, 0,
    ];
    let element = GraphicsElement { kind: 1, description: b"", orders: &short, wide_coordinates: false };
    let mut surface = [0; 20 * 20];
    let mut ps = Gpi::new(&mut surface, 20, 20, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.open(1).unwrap();
    store.element(&element, &mut ps).unwrap();
    store.close().unwrap();
    let mut wide = [0; 52];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcLong), &mut wide), Ok(52));
    assert_eq!(&wide[18..20], &[0xe3, 28]);
    assert_eq!(&wide[36..48], &[0, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 90, 0]);
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.pel_at(Point::new(1, 1)), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(Point::new(9, 9)), Ok(Rgb::WHITE));
    assert_eq!(ps.position(), Point::new(10, 9));

    ps.erase();
    store.put_data(PcLong, &wide, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.position(), Point::new(10, 9));
    assert_eq!(ps.pel_at(Point::new(1, 1)), Ok(Rgb::WHITE));
    let current = [0xa3, 14, 14, 0, 14, 0, 0x80, 0, 0, 0, 90, 0, 0, 0, 90, 0];
    store.put_data(PcShort, &current, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.position(), Point::new(11, 14));
}

#[test]
fn retained_partial_arc_keeps_complete_turns_and_dash_phase() {
    use dcpu32_gpi::{
        arc::ArcParams,
        segments::{PointOrderStorage, SegmentAttr, SegmentStore},
        LineStyle,
    };
    let mut direct = [0; 24 * 24];
    let mut retained = [0; 24 * 24];
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut expected = Gpi::new(&mut direct, 24, 24, &palette).unwrap();
    let mut ps = Gpi::new(&mut retained, 24, 24, &palette).unwrap();
    let params = ArcParams { p: 6, q: 4, r: 0, s: 0 };
    for target in [&mut expected, &mut ps] {
        target.set_foreground(-2).unwrap();
        target.set_arc_params(params).unwrap();
        target.set_line_style(LineStyle::Dashed { on: 2, off: 2 }).unwrap();
        target.set_position(Point::new(1, 1)).unwrap();
    }
    let center = Point::new(12, 12);
    let start = 32 << 16;
    let sweep = 1170 << 16;
    expected.partial_arc(center, 1 << 16, start, sweep).unwrap();
    let mut bytes = [0; 88];
    let mut storage = PointOrderStorage { bytes: Some(&mut bytes) };
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.open(1).unwrap();
    store.partial_arc(&mut ps, center, 1 << 16, start, sweep, Some(&mut storage)).unwrap();
    assert_eq!(ps.position(), Point::new(1, 1));
    assert_eq!(store.query_element_info(), Ok((0xa3, &[][..], 88)));
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.position(), expected.position());
    assert_eq!(ps.pixels(), expected.pixels());
    let target = Point::new(22, 21);
    ps.line(target).unwrap();
    expected.line(target).unwrap();
    assert_eq!(ps.pixels(), expected.pixels());
}

#[test]
fn segment_point_arc_orders_replay_after_coordinate_conversion() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcLong, S370Short},
        segments::SegmentStore,
        transform::MatrixMode,
    };
    let mut pixels = [0; 24 * 20];
    let mut ps = Gpi::new(&mut pixels, 24, 20, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let original = ps.arc_params();
    let mut long = [0; 46];
    let mut store = SegmentStore::new();
    let orders = [
        0x22, 8, 0, 2, 0, 1, 0, 0, 0, 0,
        0x21, 4, 0, 18, 0, 10,
        0x86, 8, 0, 2, 0, 10, 0, 10, 0, 14,
    ];
    store.open(1).unwrap();
    let mut consumed = 0;
    store.put_data(S370Short, &orders, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, orders.len());
    assert_eq!(ps.arc_params(), original);
    assert_eq!(ps.position(), Point::default());
    assert!(ps.pixels().iter().all(|&pel| pel == 0));
    store.close().unwrap();
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcLong), &mut long), Ok(46));
    assert_eq!(&long[..6], &[0x22, 16, 2, 0, 0, 0]);
    assert_eq!(&long[28..34], &[0x86, 16, 2, 0, 0, 0]);
    store.open(2).unwrap();
    store.put_data(PcLong, &long, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, long.len());
    store.close().unwrap();
    store
        .set_segment_transform(2, &[1 << 16, 0, 0, 0, 1 << 16, 0, 3], MatrixMode::Replace)
        .unwrap();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.position(), Point::new(10, 14));
    for point in [Point::new(21, 10), Point::new(5, 10), Point::new(13, 6)] {
        assert_eq!(ps.pel_at(point), Ok(Rgb::WHITE), "{point:?}");
    }

    ps.erase();
    let given = [0xc6, 12, 0, 18, 0, 10, 0, 2, 0, 10, 0, 10, 0, 14];
    store.put_data(S370Short, &given, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, given.len());
    assert_eq!(ps.pel_at(Point::new(10, 6)), Ok(Rgb::WHITE));
    assert_eq!(ps.position(), Point::new(10, 14));

    let missing_end = [0x86, 4, 0, 1, 0, 2];
    assert_eq!(
        store.put_data(S370Short, &missing_end, &mut consumed, &mut ps),
        Err(GpiError::INVALID_PARAMETER)
    );
    assert_eq!(consumed, 0);
    assert_eq!(ps.position(), Point::new(10, 14));
}

#[test]
fn get_data_reencodes_segment_and_resumes_inside_coordinates() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::*,
        segments::{Element, SegmentStore},
    };
    let mut pixels = [0; 4];
    let mut ps = Gpi::new(&mut pixels, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut copy = [0; 12];
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    store.record(Element::Move(Point::new(-1, 0))).unwrap();
    store.record(Element::Line(Point::new(2, 0))).unwrap();
    let mut offset = 0;
    let mut format = Some(S370Short);
    assert!(store
        .get_data(1, &mut offset, &mut format, &mut copy)
        .is_err());
    store.close().unwrap();
    store.open(2).unwrap();
    for chunk in copy.chunks_mut(3) {
        assert_eq!(store.get_data(1, &mut offset, &mut format, chunk), Ok(3));
    }
    assert_eq!(
        (offset, copy),
        (12, [0x21, 4, 0xff, 0xff, 0, 0, 0x81, 4, 0, 2, 0, 0])
    );
    assert_eq!(store.get_data(1, &mut offset, &mut format, &mut [0]), Ok(0));
    assert!(store.get_data(1, &mut 13, &mut format, &mut [0]).is_err());
    let mut consumed = 0;
    store
        .put_data(format.unwrap(), &copy, &mut consumed, &mut ps)
        .unwrap();
    store.close().unwrap();
    let mut long = [0; 20];
    format = None;
    assert_eq!(store.get_data(2, &mut 0, &mut format, &mut long), Ok(20));
    assert_eq!(format, Some(PcLong));
    assert_eq!(
        long,
        [0x21, 8, 255, 255, 255, 255, 0, 0, 0, 0, 0x81, 8, 2, 0, 0, 0, 0, 0, 0, 0]
    );
    ps.set_foreground(-2).unwrap();
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 1, 0]);
}

#[test]
fn get_data_splits_widened_polyline_without_moving_the_pen_again() {
    use dcpu32_gpi::{metafile::CoordinateFormat::*, segments::SegmentStore};
    let mut data = [0; 254];
    data[..2].copy_from_slice(&[0xc1, 252]);
    let mut pixels = [0; 1];
    let mut ps = Gpi::new(&mut pixels, 1, 1, &[Rgb::BLACK]).unwrap();
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    store.put_data(PcShort, &data, &mut 0, &mut ps).unwrap();
    store.close().unwrap();
    let mut out = [0; 510];
    assert_eq!(store.get_data(1, &mut 0, &mut None, &mut out), Ok(510));
    assert_eq!(&out[..2], &[0xc1, 248]);
    assert_eq!(&out[250..252], &[0x81, 248]);
    assert_eq!(&out[500..502], &[0x81, 8]);
}

#[test]
fn destroy_region_requires_the_creating_device() {
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut a = [0; 3];
    let mut b = [0; 3];
    let mut first = Gpi::new(&mut a, 3, 1, &palette).unwrap();
    let mut second = Gpi::new(&mut b, 3, 1, &palette).unwrap();
    let mut handle = first.create_region(&[Rect::new(1, 0, 3, 1)]).unwrap();
    let mut empty = second.create_region(&[]).unwrap();
    assert_eq!(
        second.destroy_region(&mut handle),
        Err(GpiError::INVALID_HANDLE)
    );
    first.set_foreground(-2).unwrap();
    let region = first.resolve_region(&handle).unwrap();
    first.paint_region(&region).unwrap();
    drop(region);
    assert_eq!(first.pixels(), &[0, 1, 1]);
    assert_eq!(
        second.set_region(&mut handle, &[]),
        Err(GpiError::INVALID_HANDLE)
    );
    first.set_region(&mut handle, &[]).unwrap();
    assert_eq!(
        first.resolve_region(&handle).unwrap().rectangles().count(),
        0
    );
    first.destroy_region(&mut handle).unwrap();
    assert_eq!(first.resolve_region(&handle).unwrap_err(), GpiError::INVALID_HANDLE);
    assert_eq!(
        first.destroy_region(&mut handle),
        Err(GpiError::INVALID_HANDLE)
    );
    second.destroy_region(&mut empty).unwrap();
}

#[test]
fn device_caps_describe_the_surface_independently_of_the_viewport() {
    use dcpu32_gpi::device::*;
    let mut pixels = [0; 60];
    let colors = [Rgb::BLACK, Rgb::WHITE, Rgb::new(1, 2, 3)];
    let mut ps = Gpi::new(&mut pixels, 12, 5, &colors).unwrap();
    ps.set_page_viewport(Rect::new(2, 1, 7, 3)).unwrap();
    let mut caps = [-1; 4];
    ps.query_device_caps(CAPS_WIDTH, &mut caps).unwrap();
    assert_eq!(caps, [12, 5, 1, 0]);
    let device = ps.query_device().capabilities();
    assert_eq!(core::mem::size_of::<HardcopyInfo>(), 68);
    assert_eq!(device.query_hardcopy_caps(0, 0, false), Ok(0));
    assert_eq!(device.query_hardcopy_caps(0, 1, true), Ok(0));
    assert_eq!(device.query_hardcopy_caps(0, 1, false), Err(GpiError::INVALID_PARAMETER));
    ps.query_device_caps(CAPS_COLORS, &mut caps).unwrap();
    assert_eq!(caps, [3, 1, 4, 0]);
    let mut preferred = [0; 2];
    ps.query_device_bitmap_formats(&mut preferred).unwrap();
    assert_eq!(caps[1..3], preferred);
    assert_eq!(
        ps.query_device_caps(CAPS_HEIGHT_IN_CHARS, &mut caps),
        Err(GpiError::UNSUPPORTED)
    );
    assert_eq!(caps, [3, 1, 4, 0]);
    use dcpu32_gpi::pmgre::{gre_entry6_caps, QUERY_DEVICE_CAPS};
    assert_eq!(
        gre_entry6_caps(&ps, CAPS_WIDTH, &mut caps, 2, 0, QUERY_DEVICE_CAPS),
        Ok(1)
    );
    assert_eq!(caps, [12, 5, 4, 0]);
    for (count, reserved, selector) in [
        (-1, 0, QUERY_DEVICE_CAPS),
        (5, 0, QUERY_DEVICE_CAPS),
        (1, 1, QUERY_DEVICE_CAPS),
        (1, 0, 0),
    ] {
        assert!(gre_entry6_caps(&ps, CAPS_WIDTH, &mut caps, count, reserved, selector).is_err());
        assert_eq!(caps, [12, 5, 4, 0]);
    }
    assert!(ps.query_device_caps(i32::MAX, &mut caps).is_err());
    assert!(ps.query_device_caps(-1, &mut caps).is_err());
}

#[test]
fn associated_device_and_ps_queries_keep_page_dimensions() {
    use dcpu32_gpi::{device::*, pmgre};
    let mut pixels = [0; 24];
    let mut ps = Gpi::new(&mut pixels, 6, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_page_viewport(Rect::new(1, 1, 3, 2)).unwrap();
    let dc = ps.query_device();
    assert!(core::ptr::eq(dc, ps.query_device()));
    let mut caps = [0; 2];
    dc.query_device_caps(CAPS_WIDTH, &mut caps).unwrap();
    assert_eq!(caps, [6, 4]);
    let mut size = Point::default();
    let raw = pmgre::gre_entry4_query_ps(&ps, &mut size, 0, pmgre::QUERY_PS).unwrap();
    assert_eq!(raw, GPIA_ASSOC | GPIF_LONG | PU_PELS);
    assert_eq!(ps.query_ps(&mut size), Ok(raw & !GPIA_ASSOC));
    assert_eq!(size, Point::new(6, 4));
    for (reserved, selector) in [(1, pmgre::QUERY_PS), (0, 0)] {
        let mut unchanged = Point::new(99, 98);
        assert!(pmgre::gre_entry4_query_ps(&ps, &mut unchanged, reserved, selector).is_err());
        assert_eq!(unchanged, Point::new(99, 98));
    }
}

#[test]
fn reset_levels_close_brackets_and_release_only_requested_resources() {
    use dcpu32_gpi::{
        bitmap::{Bitmap, BitmapInfo},
        device::*,
        region::Region,
        segments::{Element, SegmentAttr, SegmentStore},
    };
    let clip = Region::from_rects(&[Rect::new(0, 0, 1, 1)]).unwrap();
    let tile = Bitmap::new(
        BitmapInfo {
            width: 1,
            height: 1,
            bits: 1,
        },
        &[],
        &[0; 4],
    )
    .unwrap();
    let mut store = SegmentStore::new();
    let mut pixels = [0; 3];
    let mut ps =
        Gpi::new_with_code_page(&mut pixels, 3, 1, &[Rgb::BLACK, Rgb::WHITE], 437).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    ps.set_logical_color(50, Rgb::WHITE).unwrap();
    ps.set_cp(850).unwrap();
    ps.set_bitmap_id(4, &tile).unwrap();
    ps.set_clip_region(Some(&clip));
    store.set_initial_segment_attr(SegmentAttr::Visible, false);
    store.open(3).unwrap();
    store.record(Element::Pel(Point::default())).unwrap();
    ps.begin_path(1).unwrap();
    ps.set_position(Point::new(2, 0)).unwrap();
    for invalid in [0, 8, u32::MAX] {
        assert_eq!(
            ps.reset_ps(&mut store, invalid),
            Err(GpiError::INVALID_PARAMETER)
        );
    }
    assert_eq!(store.open_segment(), Some(3));
    assert_eq!(ps.position(), Point::new(2, 0));
    ps.reset_ps(&mut store, GRES_ATTRS).unwrap();
    assert_eq!(ps.position(), Point::default());
    assert_eq!(ps.query_cp(), 437);
    assert!(ps.end_path().is_err());
    assert!(store.open_segment().is_none());
    assert_eq!(store.element_count(3), Ok(1));
    assert!(ps.clip_region().is_some());
    ps.reset_ps(&mut store, GRES_ATTRS | GRES_SEGMENTS).unwrap();
    assert!(ps.clip_region().is_none());
    assert!(store.element_count(3).is_err());
    assert!(store.initial_segment_attr(SegmentAttr::Visible));
    assert_eq!(ps.number_set_ids(), 1);
    assert_eq!(ps.logical_color(50).rgb, Rgb::WHITE);
    ps.reset_ps(&mut store, GRES_ALL).unwrap();
    assert_eq!(ps.number_set_ids(), 0);
    assert_eq!(ps.logical_color(50).rgb, Rgb::BLACK);
    for option in [GRES_ALL | GRES_ATTRS, GRES_ALL | GRES_SEGMENTS, 7] {
        ps.set_bitmap_id(4, &tile).unwrap();
        ps.reset_ps(&mut store, option).unwrap();
        assert_eq!(ps.number_set_ids(), 0);
    }
    assert_eq!(ps.pixels(), &[1, 0, 0]);
}

#[test]
fn short_presentation_checks_retained_coordinates_and_exports_native_orders() {
    use dcpu32_gpi::{
        device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, GPIF_SHORT, PU_PELS},
        metafile::CoordinateFormat::{PcLong, PcShort, S370Short},
        segments::{DrawMode, PointOrderStorage, SegmentAttr, SegmentChange, SegmentStore},
        DeviceContext,
    };
    let mut surface = [0; 9];
    let mut storage = None;
    let mut order_buffer = [0; 20];
    let dc = DeviceContext::memory(&mut surface, 3, 3, &[Rgb::BLACK]).unwrap();
    let dc_slot = NativeDc::default();
    let mut device = NativeDevice::new(dc, &dc_slot, &mut storage).unwrap();
    assert!(matches!(
        device.create(Point::default(), PU_PELS | GPIF_SHORT | GPIF_LONG | GPIA_ASSOC),
        Err(GpiError::INVALID_PARAMETER),
    ));
    let ps = device.create(Point::default(), PU_PELS | GPIF_SHORT | GPIA_ASSOC).unwrap();
    assert_eq!(ps.query_ps(&mut Point::default()), Ok(PU_PELS | GPIF_SHORT));
    let mut segments = SegmentStore::new();
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    ps.change_segment(&mut segments, SegmentChange::DrawingMode(DrawMode::DrawAndRetain)).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Open(1)).unwrap();
    let start = Point::new(-2, 3);
    segments.move_to(ps, start).unwrap();
    let invalid = Point::new(32768, 0);
    assert_eq!(segments.move_to(ps, invalid), Err(GpiError::INVALID_PARAMETER));
    let pointer = segments.element_pointer();
    let zero = Point::default();
    assert_eq!(
        segments.wc_bit_blt(ps, None, [zero, invalid, zero, zero], 0xff, 0),
        Err(GpiError::INVALID_PARAMETER),
    );
    assert_eq!(
        segments.wc_bit_blt(ps, None, [Point::new(1, 0), zero, zero, zero], 0xff, 0),
        Err(GpiError::INVALID_PARAMETER),
    );
    assert_eq!(segments.element_pointer(), pointer);
    let mut orders = PointOrderStorage { bytes: Some(&mut order_buffer) };
    assert_eq!(segments.poly_line(ps, &[Point::default(), invalid], Some(&mut orders)), Err(GpiError::INVALID_PARAMETER));
    assert!(orders.bytes.is_some());
    assert_eq!((segments.element_pointer(), ps.position()), (1, start));
    ps.change_segment(&mut segments, SegmentChange::Close).unwrap();
    ps.change_segment(&mut segments, SegmentChange::DrawingMode(DrawMode::Retain)).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Open(1)).unwrap();
    segments.set_element_pointer(1).unwrap();
    assert_eq!(segments.query_element_info().unwrap(), (0x21, &[][..], 6));
    let mut bytes = [0; 6];
    assert_eq!(segments.query_element_bytes(0, &mut bytes), Ok(6));
    assert_eq!(bytes, [0x21, 4, 0xfe, 0xff, 3, 0]);
    ps.change_segment(&mut segments, SegmentChange::Close).unwrap();

    let mut format = None;
    assert_eq!(segments.get_data(1, &mut 0, &mut format, &mut bytes), Ok(6));
    assert_eq!(format, Some(PcShort));
    assert_eq!(bytes, [0x21, 4, 0xfe, 0xff, 3, 0]);
    assert_eq!(segments.get_data(1, &mut 0, &mut Some(S370Short), &mut bytes), Ok(6));
    assert_eq!(bytes, [0x21, 4, 0xff, 0xfe, 0, 3]);
    let mut wide = [0; 10];
    assert_eq!(segments.get_data(1, &mut 0, &mut Some(PcLong), &mut wide), Ok(10));
    assert_eq!(wide, [0x21, 8, 0xfe, 0xff, 0xff, 0xff, 3, 0, 0, 0]);

    ps.set_ps(&mut segments, Point::new(8, 9), PU_PELS | GPIF_LONG).unwrap();
    assert_eq!(ps.query_ps(&mut Point::default()), Ok(PU_PELS | GPIF_SHORT));
    assert!(segments.element_count(1).is_err());
    device.destroy(None).unwrap();
    let ps = device.create(Point::default(), PU_PELS | GPIA_ASSOC).unwrap();
    assert_eq!(ps.coordinate_format(), PcShort);
}

#[test]
fn display_escape_returns_only_complete_vio_cell_fields() {
    use dcpu32_gpi::{
        device::{DeviceEscape, DEVESC_QUERYESCSUPPORT, DEVESC_QUERYVIOCELLSIZES}, DeviceContext,
    };
    let mut pixels = vec![0; 720 * 348];
    let display = DeviceContext::hercules(&mut pixels).unwrap().capabilities();
    for (capacity, size) in [(0, 0), (3, 0), (4, 4), (8, 8), (12, 8), (16, 16), (20, 16)] {
        let mut bytes = [0xff; 20];
        let mut data = DeviceEscape { input: &[], output: &mut bytes[..capacity], written: usize::MAX, presentation: None };
        assert_eq!(display.escape(DEVESC_QUERYVIOCELLSIZES, &mut data), 1);
        assert_eq!(data.written, size);
        let count = u8::from(size == 16);
        assert_eq!(bytes[..size], [1, 0, 0, 0, count, 0, 0, 0, 9, 0, 0, 0, 14, 0, 0, 0][..size]);
        assert!(bytes[size..].iter().all(|&byte| byte == 0xff));
    }
    let mut data = DeviceEscape { input: &[2, 0], output: &mut [], written: usize::MAX, presentation: None };
    assert_eq!(display.escape(DEVESC_QUERYESCSUPPORT, &mut data), -1);
    assert_eq!(display.escape(-1, &mut data), -1);
    assert_eq!(display.escape(65536, &mut data), -1);
    assert_eq!(display.escape(8150, &mut data), 0);
    assert_eq!(data.written, usize::MAX);
}

#[test]
fn ibm4201_device_names_validate_both_output_arrays_before_writing() {
    use dcpu32_gpi::device::DeviceNames;

    let mut names = [[0xa5; 32]; 2];
    let mut descriptions = [[0xa5; 64]];
    let mut types = [[0xa5; 16]; 2];
    let mut request = DeviceNames {
        driver: b"IBM4201", name_count: 2, names: &mut names, descriptions: &mut descriptions,
        data_type_count: 2, data_types: &mut types,
    };
    assert_eq!(request.query_ibm4201(), Err(GpiError::CAPACITY));
    assert_eq!(request.names, [[0xa5; 32]; 2]);
    assert_eq!(request.descriptions, [[0xa5; 64]]);
    assert_eq!(request.data_types, [[0xa5; 16]; 2]);
    assert_eq!((request.name_count, request.data_type_count), (2, 2));
    request.name_count = 0;
    request.data_type_count = -1;
    assert_eq!(request.query_ibm4201(), Err(GpiError::INVALID_PARAMETER));
    request.data_type_count = 2;
    request.query_ibm4201().unwrap();
    assert_eq!((request.name_count, request.data_type_count), (2, 2));
    assert_eq!(request.names, [[0xa5; 32]; 2]);
    assert_eq!(request.descriptions, [[0xa5; 64]]);
    assert_eq!(&request.data_types[0], b"IBM_Q_STD\0\xa5\xa5\xa5\xa5\xa5\xa5");
    assert_eq!(&request.data_types[1], b"IBM_Q_RAW\0\xa5\xa5\xa5\xa5\xa5\xa5");
}

#[test]
fn direct_printer_escape_writes_binary_data_without_a_job() {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_GETSCALINGFACTOR,
        DEVESC_NEXTBAND, DEVESC_QUERYESCSUPPORT, DEVESC_RAWDATA, OD_DIRECT, OD_MEMORY,
    };

    let dc = NativeDc::with_direct_printer(|bytes| bytes == b"PAGE-ONE\0\r\n");
    let mut storage = None;
    let mut device = NativeDevice::unopened(&dc, &mut storage).unwrap();
    let mut request = DeviceOpen { pixels: None, size: Point::default(), colors: &[] };
    let mut escape = DeviceEscape { input: b"PAGE-ONE\0\r\n", output: &mut [0xff], written: usize::MAX, presentation: None };
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut escape), -1);
    assert_eq!(device.open(OD_MEMORY, &mut request), Err(GpiError::UNSUPPORTED));
    device.open(OD_DIRECT, &mut request).unwrap();
    assert_eq!(device.open(OD_DIRECT, &mut request), Err(GpiError::INVALID_HANDLE));
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut escape), 1);
    let code = DEVESC_RAWDATA.to_le_bytes();
    escape.input = &code;
    assert_eq!(dc.escape(DEVESC_QUERYESCSUPPORT, &mut escape), 1);
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut escape), -1);
    escape.input = &code[..2];
    assert_eq!(dc.escape(DEVESC_QUERYESCSUPPORT, &mut escape), -1);
    for (code, support, result) in [(DEVESC_NEXTBAND, 1, -1), (DEVESC_GETSCALINGFACTOR, 0, 0)] {
        let query = code.to_le_bytes();
        let mut output = [0xa5; 16];
        let mut data = DeviceEscape {
            input: &query, output: &mut output, written: usize::MAX, presentation: None,
        };
        assert_eq!(dc.escape(DEVESC_QUERYESCSUPPORT, &mut data), support);
        data.input = &[];
        assert_eq!(dc.escape(code, &mut data), result);
        assert_eq!(data.written, usize::MAX);
        assert_eq!(output, [0xa5; 16]);
    }
    assert_eq!(escape.written, usize::MAX);
    assert_eq!(escape.output, [0xff]);
    device.close().unwrap();
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut escape), -1);
    device.open(OD_DIRECT, &mut request).unwrap();
    device.close().unwrap();
}

#[test]
fn printer_escape_appends_to_the_journal_without_reaching_the_port() {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_QUERYESCSUPPORT, DEVESC_STD_JOURNAL, OD_DIRECT,
    };
    use std::cell::RefCell;

    let written = RefCell::new(Vec::new());
    let append = |bytes: &[u8]| {
        if bytes == b"fail" {
            return false;
        }
        written.borrow_mut().extend_from_slice(bytes);
        true
    };
    fn printer(_: &[u8]) -> bool {
        panic!("journal bytes reached the printer port")
    }
    let with_journal = NativeDc::with_direct_printer(printer).with_printer_journal(&append);
    let without_journal = NativeDc::with_direct_printer(printer);
    let mut slot = None;
    let query = DEVESC_STD_JOURNAL.to_le_bytes();
    let mut output = [0xa5; 8];
    let mut data = DeviceEscape { input: &query, output: &mut output, written: usize::MAX, presentation: None };
    for (dc, expected) in [(&with_journal, 1), (&without_journal, 1713)] {
        let mut device = NativeDevice::unopened(dc, &mut slot).unwrap();
        device.open(OD_DIRECT, &mut DeviceOpen { pixels: None, size: Point::default(), colors: &[] }).unwrap();
        data.input = &query;
        assert_eq!(dc.escape(DEVESC_QUERYESCSUPPORT, &mut data), 1);
        data.input = &[];
        assert_eq!(dc.escape(DEVESC_STD_JOURNAL, &mut data), 1);
        data.input = &[0, 0xab, 0, 0x80];
        assert_eq!(dc.escape(DEVESC_STD_JOURNAL, &mut data), expected);
        data.input = b"fail";
        assert_eq!(dc.escape(DEVESC_STD_JOURNAL, &mut data), 1713);
        assert_eq!(data.written, usize::MAX);
        assert_eq!(data.output, &[0xa5; 8]);
        device.close().unwrap();
    }
    assert_eq!(*written.borrow(), [0, 0xab, 0, 0x80]);
}

#[test]
fn metafile_printer_replays_binary_escapes_only_after_validation() {
    use dcpu32_gpi::device::{
        DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, IBM4201_PAGE_BYTES, IBM4201_PAGE_PELS, OD_DIRECT, PU_PELS,
    };
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::{DrawMode, SegmentStore};
    use std::cell::{Cell, RefCell};

    thread_local! {
        static PRINTED: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        static FAIL: Cell<bool> = const { Cell::new(false) };
    }

    let mut raster = vec![0; IBM4201_PAGE_PELS];
    let mut encoded = vec![0; IBM4201_PAGE_BYTES];
    let dc = NativeDc::with_raster_printer(|bytes| {
        if FAIL.get() {
            return false;
        }
        PRINTED.with_borrow_mut(|out| out.extend_from_slice(bytes));
        true
    }, &mut raster, &mut encoded).unwrap();
    let mut slot = None;
    let mut device = NativeDevice::unopened(&dc, &mut slot).unwrap();
    device.open(OD_DIRECT, &mut DeviceOpen { pixels: None, size: Point::default(), colors: &[] }).unwrap();
    let ps = device.create(Point::default(), GPIA_ASSOC | PU_PELS).unwrap();
    let mut segments = SegmentStore::new();
    segments.set_draw_mode(DrawMode::Retain).unwrap();

    let input = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 8, 0xd3, 0xa8, 0xbb, 0, 0, 0,
        0, 57, 0xd3, 0xee, 0xbb, 0, 0, 0,
        0x70, 0x0e, 0, 0, 0, 0, 0xf0, 0, 0, 33, 0, 0, 0, 0, 0, 0,
        0xfe, 0xd5, 0, 13, 0, 0x13, 0xaf, 0x3f, 0, 0, 3, 0, 0, 0, 0xab, 0, 0xcd,
        0xfe, 0xd5, 0, 12, 0, 0x13, 0xaf, 0x3f, 0, 0, 2, 0, 0, 0, 0x68, 0x1b,
        0, 8, 0xd3, 0xa9, 0xbb, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let mut broken = input;
    broken[67] = 3;
    let broken = Metafile::load(&mut broken).unwrap();
    let mut input = input;
    let metafile = Metafile::load(&mut input).unwrap();
    let mut request = PlayMetafile {
        printer: Some(&dc), options: &[], renumbered_segments: None, description: &mut [], scratch: &mut [0; 128],
    };
    assert_eq!(broken.play_with_options(ps, &mut segments, &mut request), Err(GpiError::INVALID_PARAMETER));
    let other = NativeDc::default();
    request.printer = Some(&other);
    assert_eq!(metafile.play_with_options(ps, &mut segments, &mut request), Err(GpiError::INVALID_HANDLE));
    request.printer = Some(&dc);
    request.options = &[0, 0, 0, 0, 0, 2];
    metafile.play_with_options(ps, &mut segments, &mut request).unwrap();
    PRINTED.with_borrow(|out| assert!(out.is_empty()));
    request.options = &[];
    metafile.play_with_options(ps, &mut segments, &mut request).unwrap();
    PRINTED.with_borrow(|out| assert_eq!(out, &[0xab, 0, 0xcd, 0x68, 0x1b]));
    FAIL.set(true);
    assert_eq!(metafile.play_with_options(ps, &mut segments, &mut request), Err(GpiError::DEVICE_ERROR));
    PRINTED.with_borrow(|out| assert_eq!(out, &[0xab, 0, 0xcd, 0x68, 0x1b]));
}

#[test]
fn direct_printer_job_escapes_partition_state_by_hdc() {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_ABORTDOC, DEVESC_DRAFTMODE,
        DEVESC_ENDDOC, DEVESC_FLUSHOUTPUT, DEVESC_NEWFRAME, DEVESC_RAWDATA, DEVESC_STARTDOC,
        OD_DIRECT, OD_INFO,
    };

    let dc = NativeDc::with_direct_printer(|_| panic!("job control must not write to the port"));
    let other = NativeDc::with_direct_printer(|_| panic!("job control must not write to the port"));
    let mut storage = None;
    let mut other_storage = None;
    let mut device = NativeDevice::unopened(&dc, &mut storage).unwrap();
    let mut other_device = NativeDevice::unopened(&other, &mut other_storage).unwrap();
    let mut request = DeviceOpen { pixels: None, size: Point::default(), colors: &[] };
    let mut data = DeviceEscape { input: &[], output: &mut [0xa5; 2], written: usize::MAX, presentation: None };
    device.open(OD_DIRECT, &mut request).unwrap();
    other_device.open(OD_DIRECT, &mut request).unwrap();
    assert_eq!(dc.escape(DEVESC_FLUSHOUTPUT, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut data), 1711);
    data.input = b"Report\0";
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut data), 1);
    data.input = &[];
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut data), 1710);
    assert_eq!(other.escape(DEVESC_ABORTDOC, &mut data), 1);
    assert_eq!(other.escape(DEVESC_FLUSHOUTPUT, &mut data), 1712);
    assert_eq!(dc.escape(DEVESC_FLUSHOUTPUT, &mut data), 1);
    assert_eq!(other.escape(DEVESC_ENDDOC, &mut data), 1712);
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_FLUSHOUTPUT, &mut data), 1712);
    assert_eq!(dc.escape(DEVESC_ABORTDOC, &mut data), 1712);
    data.input = b"Second\0";
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut data), 1);
    data.input = &[];
    assert_eq!(dc.escape(DEVESC_FLUSHOUTPUT, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_ABORTDOC, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut data), 1712);
    assert_eq!(dc.escape(DEVESC_FLUSHOUTPUT, &mut data), 1712);
    assert_eq!(data.output, [0xa5; 2]);
    assert_eq!(data.written, usize::MAX);
    device.close().unwrap();
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut data), -1);
    device.open(OD_INFO, &mut request).unwrap();
    data.input = b"Info\0";
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut data), 1);
    for code in [DEVESC_NEWFRAME, DEVESC_DRAFTMODE, DEVESC_FLUSHOUTPUT, DEVESC_ABORTDOC] {
        data.input = &[];
        assert_eq!(dc.escape(code, &mut data), 1);
    }
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut data), 1712);
    assert_eq!(dc.escape(DEVESC_FLUSHOUTPUT, &mut data), 1712);
    assert_eq!(data.output, [0xa5; 2]);
    assert_eq!(data.written, usize::MAX);
    device.close().unwrap();
    device.open(OD_DIRECT, &mut request).unwrap();
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut data), 1);
}

#[test]
fn queued_printer_publishes_only_at_enddoc_and_consumes_failed_submissions() {
    use core::cell::{Cell, RefCell};
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, PrinterQueue, DEVESC_ABORTDOC,
        DEVESC_ENDDOC, DEVESC_RAWDATA, DEVESC_STARTDOC, OD_QUEUED,
    };

    #[derive(Default)]
    struct Queue {
        staged: RefCell<Option<Vec<u8>>>,
        printed: RefCell<Vec<u8>>,
        fail: Cell<bool>,
    }

    impl PrinterQueue for Queue {
        fn start(&self, _: &[u8]) -> bool {
            assert!(self.staged.replace(Some(Vec::new())).is_none());
            true
        }

        fn append(&self, bytes: &[u8]) -> bool {
            self.staged.borrow_mut().as_mut().unwrap().extend_from_slice(bytes);
            true
        }

        fn finish(&self, submit: bool) -> Option<u16> {
            let bytes = self.staged.take().unwrap();
            if submit {
                if self.fail.get() {
                    self.printed.borrow_mut().extend_from_slice(&bytes[..1]);
                    return None;
                }
                self.printed.borrow_mut().extend(bytes);
            }
            Some(42)
        }
    }

    let queue = Queue::default();
    let dc = NativeDc::with_direct_printer(|_| panic!("queued bytes bypassed the spool"))
        .with_printer_queue(&queue);
    let mut storage = None;
    let mut device = NativeDevice::unopened(&dc, &mut storage).unwrap();
    let mut request = DeviceOpen { pixels: None, size: Point::default(), colors: &[] };
    device.open(OD_QUEUED, &mut request).unwrap();
    let mut answer = [0xa5; 4];
    let mut data = DeviceEscape { input: b"Binary\0", output: &mut answer, written: 0, presentation: None };
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut data), -1);
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut data), 1);
    assert!(queue.printed.borrow().is_empty());
    assert_eq!(dc.escape(DEVESC_ABORTDOC, &mut data), 1);
    assert!(queue.printed.borrow().is_empty());
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut data), 1);
    assert_eq!(data.written, 2);
    assert_eq!(data.output, [42, 0, 0xa5, 0xa5]);
    assert_eq!(&*queue.printed.borrow(), b"Binary\0");

    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut data), 1);
    queue.fail.set(true);
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut data), -1);
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut data), 1712);
    assert_eq!(&*queue.printed.borrow(), b"Binary\0B");
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut data), 1);
    assert_eq!(dc.escape(DEVESC_RAWDATA, &mut data), 1);
    device.close().unwrap();
    assert!(queue.staged.borrow().is_none());
    assert_eq!(&*queue.printed.borrow(), b"Binary\0B");
}

#[test]
fn ibm4201_prints_original_standard_spool_metafile() {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_ENDDOC, DEVESC_STARTDOC,
        GPIA_ASSOC, IBM4201_PAGE_BYTES, IBM4201_PAGE_PELS, OD_DIRECT, PU_PELS,
    };
    use dcpu32_gpi::metafile::{Metafile, PlayMetafile};
    use dcpu32_gpi::segments::SegmentStore;
    use std::cell::RefCell;

    thread_local! {
        static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    let mut raster = vec![0; IBM4201_PAGE_PELS];
    let mut encoded = vec![0; IBM4201_PAGE_BYTES];
    let dc = NativeDc::with_raster_printer(|bytes| {
        OUTPUT.with_borrow_mut(|output| output.extend_from_slice(bytes));
        true
    }, &mut raster, &mut encoded).unwrap();
    let mut slot = None;
    let mut device = NativeDevice::unopened(&dc, &mut slot).unwrap();
    device.open(OD_DIRECT, &mut DeviceOpen { pixels: None, size: Point::default(), colors: &[] }).unwrap();
    let ps = device.create(Point::default(), GPIA_ASSOC | PU_PELS).unwrap();
    let mut segments = SegmentStore::new();
    let mut play = PlayMetafile {
        // IBMPRINT.DLL 4.99, segment 9, prepares these ten GpiPlayMetaFile options.
        printer: Some(&dc), options: &[0, 1, 0, 3, 1, 1, 3, 1, 0, 0], renumbered_segments: None,
        description: &mut [], scratch: &mut [0; 818],
    };
    let mut bytes = *include_bytes!("fixtures/ibm4201-std-line.met");
    // Unknown data in the printer prolog must fail before replay writes a page.
    let mut unknown = bytes;
    assert_eq!(&unknown[0x2b6..0x2c0], &[0xfe, 0xd5, 0, 6, 0, 0x11, 0, 0, 0, 0]);
    unknown[0x2bc] = 1;
    let mut escape = DeviceEscape { input: b"Raster\0", output: &mut [], written: 0, presentation: None };
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut escape), 1);
    assert_eq!(Metafile::load(&mut unknown).unwrap().play_with_options(ps, &mut segments, &mut play),
        Err(GpiError::UNSUPPORTED));
    OUTPUT.with_borrow(|output| assert!(output.is_empty()));
    Metafile::load(&mut bytes).unwrap().play_with_options(ps, &mut segments, &mut play).unwrap();
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut escape), 1);
    OUTPUT.with_borrow(|output| assert_eq!(&output[..],
        include_bytes!("fixtures/ibm4201-line-newframe-enddoc.bin")));

    OUTPUT.with_borrow_mut(Vec::clear);
    let mut width = *include_bytes!("fixtures/ibm4201-std-line-width.met");
    assert_eq!(dc.escape(DEVESC_STARTDOC, &mut escape), 1);
    Metafile::load(&mut width).unwrap().play_with_options(ps, &mut segments, &mut play).unwrap();
    assert_eq!(ps.line_width_geom(), 3);
    assert_eq!(dc.escape(DEVESC_ENDDOC, &mut escape), 1);
    OUTPUT.with_borrow(|output| assert_eq!(&output[..],
        include_bytes!("fixtures/ibm4201-line-newframe-enddoc.bin")));
}

#[test]
fn standard_queued_dc_records_escapes_and_reuses_storage_after_failure() {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_ABORTDOC, DEVESC_ENDDOC,
        DEVESC_FLUSHOUTPUT, DEVESC_NEWFRAME, DEVESC_RAWDATA, DEVESC_STARTDOC, CAPS_FAMILY,
        GPIA_ASSOC, OD_QUEUED, PU_PELS,
    };
    use dcpu32_gpi::metafile::Metafile;
    use std::cell::{Cell, RefCell};

    let mut bytes = vec![0; 65_536];
    let published = RefCell::new(Vec::new());
    let fail = Cell::new(false);
    let publish = |met: &[u8]| {
        if fail.get() { return false; }
        published.replace(met.to_vec());
        true
    };
    let dc = NativeDc::with_standard_spool(&mut bytes, &publish);
    let mut slot = None;
    let mut device = NativeDevice::unopened(&dc, &mut slot).unwrap();
    device.open(OD_QUEUED, &mut DeviceOpen { pixels: None, size: Point::default(), colors: &[] }).unwrap();
    let mut family = [0; 1];
    dc.capabilities().unwrap().query(CAPS_FAMILY + 1, &mut family).unwrap();
    assert_eq!(family, [OD_QUEUED]);
    let ps = device.create(Point::default(), GPIA_ASSOC | PU_PELS).unwrap();
    fn escape<'a>(dc: &NativeDc<'a>, ps: &mut Gpi<'a>, code: i32, input: &[u8]) -> i32 {
        let mut output = [0xa5; 2];
        let mut request = DeviceEscape { input, output: &mut output, written: 77, presentation: Some(ps) };
        let rc = dc.escape(code, &mut request);
        assert_eq!(request.written, 77);
        assert_eq!(output, [0xa5; 2]);
        rc
    }
    for (end, result) in [(DEVESC_ABORTDOC, 1), (DEVESC_ENDDOC, -1), (DEVESC_ENDDOC, 1)] {
        fail.set(result == -1);
        assert_eq!(escape(&dc, ps, DEVESC_STARTDOC, b"Line job\0"), 1);
        assert_eq!(escape(&dc, ps, DEVESC_STARTDOC, b"Another\0"), 1710);
        ps.set_foreground(-1).unwrap();
        ps.set_position(Point::new(1, 1)).unwrap();
        ps.line(Point::new(12, 1)).unwrap();
        assert_eq!(escape(&dc, ps, DEVESC_RAWDATA, b"A\0B"), 1);
        assert_eq!(escape(&dc, ps, DEVESC_FLUSHOUTPUT, &[]), 1);
        assert_eq!(escape(&dc, ps, DEVESC_NEWFRAME, &[]), 1);
        assert!(published.borrow().is_empty());
        assert_eq!(escape(&dc, ps, end, &[]), result);
        assert_eq!(escape(&dc, ps, DEVESC_ENDDOC, &[]), 1712);
    }

    let mut file = published.take();
    fn graphics_fields(mut fields: &[u8]) -> Vec<&[u8]> {
        let mut graphics = Vec::new();
        while !fields.is_empty() {
            let length = usize::from(u16::from_be_bytes([fields[0], fields[1]]));
            if fields[3..5] == [0xee, 0xbb] {
                assert!(length <= i16::MAX as usize);
                graphics.push(&fields[8..length]);
            }
            fields = &fields[length..];
        }
        graphics
    }
    let graphics = graphics_fields(&file);
    assert_eq!(graphics.len(), 1);
    assert_eq!(usize::from(u16::from_be_bytes([graphics[0][8], graphics[0][9]])), graphics[0].len() - 16);
    let escape_codes: Vec<_> = file.windows(10)
        .filter(|window| window[..2] == [0xfe, 0xd5] && window[4..6] == [0, 0x13])
        .map(|window| i32::from_le_bytes(window[6..10].try_into().unwrap()))
        .collect();
    assert_eq!(escape_codes, [DEVESC_RAWDATA, DEVESC_FLUSHOUTPUT, DEVESC_NEWFRAME]);
    assert!(file.windows(3).any(|window| window == b"A\0B"));
    let met = Metafile::load(&mut file).unwrap();
    let mut title = [0; 9];
    assert_eq!(met.query_description(&mut title), Ok(9));
    assert_eq!(&title, b"Line job\0");

    assert_eq!(escape(&dc, ps, DEVESC_STARTDOC, b"Large job\0"), 1);
    let block = vec![0x5a; 16_000];
    for _ in 0..3 {
        assert_eq!(escape(&dc, ps, DEVESC_RAWDATA, &block), 1);
    }
    assert_eq!(escape(&dc, ps, DEVESC_ENDDOC, &[]), 1);
    let large = published.take();
    let graphics = graphics_fields(&large);
    assert_eq!(graphics.len(), 2);
    let segment_length = usize::from(u16::from_be_bytes([graphics[0][8], graphics[0][9]]));
    assert_eq!(segment_length, graphics.iter().map(|field| field.len()).sum::<usize>() - 16);
    assert_eq!(*graphics[1], [&[0xfe, 0xd5, 0x3e, 0x8a, 0, 0x13, 0xaf, 0x3f, 0, 0, 0x80, 0x3e, 0, 0][..], &block].concat());
}

#[test]
fn standard_spool_rejects_embedded_completion_and_discards_failed_job() {
    use dcpu32_gpi::device::{
        DeviceOpen, NativeDc, NativeDevice, PrinterQueue, DEVESC_ENDDOC, GPIA_ASSOC,
        IBM4201_PAGE_BYTES, IBM4201_PAGE_PELS, OD_QUEUED, PU_PELS,
    };
    use dcpu32_gpi::metafile::Metafile;
    use dcpu32_gpi::segments::SegmentStore;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct Queue {
        staged: RefCell<Vec<u8>>,
        printed: RefCell<Vec<u8>>,
        starts: Cell<usize>,
        reject_next_page: Cell<bool>,
    }

    impl PrinterQueue for Queue {
        fn start(&self, _: &[u8]) -> bool {
            assert!(self.staged.borrow().is_empty());
            self.starts.set(self.starts.get() + 1);
            true
        }

        fn append(&self, bytes: &[u8]) -> bool {
            let mut staged = self.staged.borrow_mut();
            if self.reject_next_page.get() && !staged.is_empty() {
                return false;
            }
            staged.extend_from_slice(bytes);
            true
        }

        fn finish(&self, submit: bool) -> Option<u16> {
            let staged = self.staged.take();
            assert!(!staged.is_empty());
            if submit {
                self.printed.borrow_mut().extend(staged);
            }
            Some(42)
        }
    }

    let queue = Queue::default();
    let mut raster = vec![0; IBM4201_PAGE_PELS];
    let mut encoded = vec![0; IBM4201_PAGE_BYTES];
    let dc = NativeDc::with_raster_printer(|_| panic!("queued bytes bypassed the spool"), &mut raster, &mut encoded)
        .unwrap().with_printer_queue(&queue);
    let mut slot = None;
    let mut device = NativeDevice::unopened(&dc, &mut slot).unwrap();
    device.open(OD_QUEUED, &mut DeviceOpen { pixels: None, size: Point::default(), colors: &[] }).unwrap();
    let ps = device.create(Point::default(), GPIA_ASSOC | PU_PELS).unwrap();
    let mut scratch = [0; 818];
    let mut bytes = *include_bytes!("fixtures/ibm4201-std-line.met");
    let mut early_end = bytes;
    early_end[0x2fa..0x2fe].copy_from_slice(&DEVESC_ENDDOC.to_le_bytes());
    assert_eq!(Metafile::load(&mut early_end).unwrap().print_spool(&dc, ps, b"Early end", &mut scratch),
        Err(GpiError::INVALID_PARAMETER));
    assert_eq!(queue.starts.get(), 0);

    let file = Metafile::load(&mut bytes).unwrap();
    queue.reject_next_page.set(true);
    assert_eq!(file.print_spool(&dc, ps, b"Failed job", &mut scratch),
        Err(GpiError::DEVICE_ERROR));
    assert!(queue.staged.borrow().is_empty());
    assert!(queue.printed.borrow().is_empty());

    queue.reject_next_page.set(false);
    file.print_spool(&dc, ps, b"Retry", &mut scratch).unwrap();
    assert_eq!(&queue.printed.borrow()[..], include_bytes!("fixtures/ibm4201-line-newframe-enddoc.bin"));
}

#[test]
fn ibm4201_raster_frame_retries_port_failure_and_keeps_ps_associated() {
    use dcpu32_gpi::device::{
        DeviceEscape, DeviceOpen, NativeDc, NativeDevice, DEVESC_ENDDOC, DEVESC_FLUSHOUTPUT,
        DEVESC_NEWFRAME, DEVESC_STARTDOC, GPIA_ASSOC, IBM4201_PAGE_BYTES, IBM4201_PAGE_PELS,
        OD_DIRECT, PU_LOMETRIC, PU_PELS,
    };
    use std::sync::Mutex;

    static PORT: Mutex<Option<Vec<u8>>> = Mutex::new(None);
    let mut pels = vec![0; IBM4201_PAGE_PELS];
    let mut encoded = vec![0; IBM4201_PAGE_BYTES];
    let dc = NativeDc::with_raster_printer(|bytes| {
        let mut port = PORT.lock().unwrap();
        let Some(stream) = port.as_mut() else { return false };
        stream.extend_from_slice(bytes);
        true
    }, &mut pels, &mut encoded).unwrap();
    let mut storage = None;
    let mut device = NativeDevice::unopened(&dc, &mut storage).unwrap();
    let mut request = DeviceOpen { pixels: None, size: Point::default(), colors: &[] };
    device.open(OD_DIRECT, &mut request).unwrap();
    let mut escape = DeviceEscape { input: b"Raster\0", output: &mut [], written: 0, presentation: None };
    {
        let ps = device.create(Point::default(), GPIA_ASSOC | PU_PELS).unwrap();
        let mut page_size = Point::default();
        assert_eq!(ps.query_ps(&mut page_size).unwrap() & 0xfc, PU_PELS);
        assert_eq!(page_size, Point::new(960, 792));
        assert_eq!(ps.query_def_char_box(), Ok(Point::new(12, 9)));
        ps.set_position(Point::new(1, 1)).unwrap();
        ps.line(Point::new(12, 1)).unwrap();
        assert_eq!(dc.escape(DEVESC_STARTDOC, &mut escape), 1);
        escape.input = &[];
        assert_eq!(dc.escape(DEVESC_NEWFRAME, &mut escape), -1);
        *PORT.lock().unwrap() = Some(Vec::new());
        assert_eq!(dc.escape(DEVESC_NEWFRAME, &mut escape), 1);
        ps.set_position(Point::new(20, 2)).unwrap();
        ps.line(Point::new(30, 2)).unwrap();
        assert_eq!(dc.escape(DEVESC_FLUSHOUTPUT, &mut escape), 1);
        assert_eq!(dc.escape(DEVESC_ENDDOC, &mut escape), 1);
        assert_eq!(PORT.lock().unwrap().take().unwrap(),
            include_bytes!("fixtures/ibm4201-line-newframe-enddoc.bin"));
        ps.set_position(Point::new(1, 1)).unwrap();
        ps.line(Point::new(12, 1)).unwrap();
        assert_eq!(dc.escape(DEVESC_FLUSHOUTPUT, &mut escape), 1712);
        escape.input = b"Two bands\0";
        assert_eq!(dc.escape(DEVESC_STARTDOC, &mut escape), 1);
        ps.set_position(Point::new(16, 121)).unwrap();
        ps.line(Point::new(28, 121)).unwrap();
        escape.input = &[];
        *PORT.lock().unwrap() = Some(Vec::new());
        assert_eq!(dc.escape(DEVESC_NEWFRAME, &mut escape), 1);
        assert_eq!(PORT.lock().unwrap().take().unwrap(),
            include_bytes!("fixtures/ibm4201-two-bands.bin"));
    }
    assert_eq!(device.close(), Err(GpiError::INVALID_HANDLE));
    device.destroy(None).unwrap();
    let ps = device.create(Point::default(), GPIA_ASSOC | PU_LOMETRIC).unwrap();
    let mut page_size = Point::default();
    assert_eq!(ps.query_ps(&mut page_size).unwrap() & 0xfc, PU_LOMETRIC);
    assert_eq!(page_size, Point::new(2032, 2794));
    device.destroy(None).unwrap();
    device.close().unwrap();
}

#[test]
fn ibm4201_capabilities_match_build_499_ranges() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, OD_DIRECT, OD_INFO};
    let dc = NativeDc::with_direct_printer(|_| panic!("query must not write to the port"));
    let mut storage = None;
    let mut device = NativeDevice::unopened(&dc, &mut storage).unwrap();
    let mut request = DeviceOpen { pixels: None, size: Point::default(), colors: &[] };
    for mode in [OD_DIRECT, OD_INFO] {
        device.open(mode, &mut request).unwrap();
        let caps = dc.capabilities().unwrap();
        let mut values = [-1; 6];
        caps.query(1, &mut values).unwrap();
        assert_eq!(values, [mode, 2, 3, 65536, 792, 960]);
        caps.query(31, &mut values).unwrap();
        assert_eq!(values, [0, 0, 2, 2, 2, 63]);
        for first in [i32::MIN, 0, 36, 37, i32::MAX] {
            assert_eq!(caps.query(first, &mut values), Err(GpiError::INVALID_PARAMETER));
            assert_eq!(values, [0, 0, 2, 2, 2, 63]);
        }
        assert_eq!(caps.query(1, &mut []), Err(GpiError::INVALID_PARAMETER));
        assert_eq!(caps.query_hardcopy_caps(0, 0, false), Err(GpiError::UNSUPPORTED));
        device.close().unwrap();
        assert!(dc.capabilities().is_none());
    }
}

#[test]
fn native_device_open_and_close_preserve_storage_and_association() {
    use dcpu32_gpi::device::{DeviceOpen, NativeDc, NativeDevice, CAPS_COLORS, GPIA_ASSOC, GPIF_LONG, OD_MEMORY, PU_PELS};
    let mut pixels = [0; 6];
    let mut second_pixels = [0; 2];
    let mut storage = None;
    let dc_slot = NativeDc::default();
    let mut device = NativeDevice::unopened(&dc_slot, &mut storage).unwrap();
    assert!(device.with_context(|_| ()).is_none());
    assert_eq!(device.close(), Err(GpiError::INVALID_HANDLE));
    let mut request = DeviceOpen { pixels: Some(&mut pixels), size: Point::new(4, 2), colors: &[Rgb::BLACK, Rgb::WHITE] };
    assert_eq!(device.open(-1, &mut request), Err(GpiError::UNSUPPORTED));
    assert_eq!(device.open(OD_MEMORY, &mut request), Err(GpiError::INVALID_SURFACE));
    assert!(request.pixels.is_some());
    assert!(device.with_context(|_| ()).is_none());
    request.size = Point::new(3, 2);
    device.open(OD_MEMORY, &mut request).unwrap();
    assert!(request.pixels.is_none());
    let mut colors = [0];
    device.with_context(|dc| dc.query_device_caps(CAPS_COLORS, &mut colors)).unwrap().unwrap();
    assert_eq!(colors, [2]);
    let mut second = DeviceOpen { pixels: Some(&mut second_pixels), size: Point::new(2, 1), colors: &[Rgb::BLACK] };
    assert_eq!(device.open(OD_MEMORY, &mut second), Err(GpiError::INVALID_HANDLE));
    assert!(second.pixels.is_some());
    let options = PU_PELS | GPIF_LONG | GPIA_ASSOC;
    let ps = device.create(Point::default(), options).unwrap();
    let mut size = Point::default();
    ps.query_ps(&mut size).unwrap();
    assert_eq!(size, Point::new(3, 2));
    assert_eq!(device.close(), Err(GpiError::INVALID_HANDLE));
    assert!(device.presentation().is_some());
    device.destroy(None).unwrap();
    device.close().unwrap();
    assert!(device.with_context(|_| ()).is_none());
    assert!(matches!(device.create(Point::default(), options), Err(GpiError::INVALID_HANDLE)));
    device.open(OD_MEMORY, &mut second).unwrap();
    device.with_context(|dc| dc.query_device_caps(CAPS_COLORS, &mut colors)).unwrap().unwrap();
    assert_eq!(colors, [1]);
    device.close().unwrap();
}

#[test]
fn associated_presentation_lifecycle_reuses_surface_and_clears_segments() {
    use dcpu32_gpi::{
        device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_ARBITRARY, PU_PELS},
        segments::SegmentStore, DeviceContext,
    };
    let mut pixels = vec![0; 720 * 348];
    let mut slot = None;
    let dc_slot = NativeDc::default();
    let mut device = NativeDevice::new(DeviceContext::hercules(&mut pixels).unwrap(), &dc_slot, &mut slot).unwrap();
    let options = GPIF_LONG | GPIA_ASSOC;
    assert!(matches!(device.create(Point::default(), options | PU_ARBITRARY), Err(GpiError::INVALID_PARAMETER)));
    assert!(matches!(device.create(Point::new(1, -1), options | PU_PELS), Err(GpiError::INVALID_PARAMETER)));
    let ps = device.create(Point::default(), options | PU_PELS).unwrap();
    let mut size = Point::default();
    assert_eq!(ps.query_ps(&mut size), Ok(GPIF_LONG | PU_PELS));
    assert_eq!(size, Point::new(720, 348));
    ps.set_foreground(-2).unwrap();
    ps.set_pel_at(Point::new(4, 3)).unwrap();
    ps.set_position(Point::new(5, 6)).unwrap();
    assert!(matches!(device.create(Point::default(), options | PU_PELS), Err(GpiError::INVALID_HANDLE)));

    let mut segments = SegmentStore::new();
    segments.open(1).unwrap();
    device.destroy(Some(&mut segments)).unwrap();
    assert!(!segments.has_open_segment());
    assert!(segments.element_count(1).is_err());
    assert_eq!(device.destroy(None), Err(GpiError::INVALID_HANDLE));

    let ps = device.create(Point::new(360, 174), options | PU_PELS).unwrap();
    assert_eq!(ps.position(), Point::default());
    assert_eq!(ps.query_ps(&mut size), Ok(GPIF_LONG | PU_PELS));
    assert_eq!(size, Point::new(360, 174));
    assert_eq!(ps.pel_at(Point::new(4, 3)), Ok(Rgb::WHITE));
    device.destroy(None).unwrap();
}

#[test]
fn unassociated_presentation_releases_the_device_and_preserves_retained_segments() {
    use dcpu32_gpi::{
        device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, GPIT_MICRO, OD_DIRECT, PU_PELS},
        segments::SegmentStore,
        DCTL_BOUNDARY, DCTL_CORRELATE, DCTL_DISPLAY, DCTL_DYNAMIC, DCTL_ERASE,
    };
    let mut slot = None;
    let mut pixels = vec![0; 720 * 348];
    let dc_slot = NativeDc::default();
    let mut device = NativeDevice::unopened(&dc_slot, &mut slot).unwrap();
    let mut segments = SegmentStore::new();
    let size = Point::new(4, 3);
    assert!(matches!(device.create(Point::default(), PU_PELS), Err(GpiError::INVALID_PARAMETER)));
    let ps = device.create(size, PU_PELS).unwrap();
    assert!(ps.associated_device().is_none());
    assert_eq!(device.associate(Some(&dc_slot), &mut segments), Err(GpiError::INVALID_HANDLE));
    let mut request = DeviceOpen {
        pixels: Some(&mut pixels),
        size,
        colors: &[Rgb::BLACK, Rgb::WHITE],
    };
    device.open(OD_DIRECT, &mut request).unwrap();
    device.associate(Some(&dc_slot), &mut segments).unwrap();
    let ps = device.presentation().unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_pel_at(Point::new(1, 1)).unwrap();
    ps.set_position(Point::new(2, 1)).unwrap();
    segments.open(1).unwrap();
    device.associate(None, &mut segments).unwrap();
    let ps = device.presentation().unwrap();
    assert!(ps.associated_device().is_none());
    assert_eq!(ps.position(), Point::default());
    assert!(!segments.has_open_segment());
    assert_eq!(segments.element_count(1), Ok(0));
    device.associate(Some(&dc_slot), &mut segments).unwrap();
    assert_eq!(device.presentation().unwrap().pel_at(Point::new(1, 1)), Ok(Rgb::WHITE));
    device.associate(None, &mut segments).unwrap();
    device.destroy(None).unwrap();
    let ps = device.create(size, PU_PELS | GPIT_MICRO | GPIA_ASSOC).unwrap();
    for control in [DCTL_ERASE, DCTL_DYNAMIC] {
        assert_eq!(ps.set_draw_control(&segments, control, 1), Err(GpiError::UNSUPPORTED));
        assert_eq!(ps.query_draw_control(control), Err(GpiError::UNSUPPORTED));
    }
    for (control, value) in [(DCTL_DISPLAY, 0), (DCTL_BOUNDARY, 1), (DCTL_CORRELATE, 1)] {
        ps.set_draw_control(&segments, control, value).unwrap();
        assert_eq!(ps.query_draw_control(control), Ok(value));
    }
    assert_eq!(device.associate(None, &mut segments), Err(GpiError::UNSUPPORTED));
    device.destroy(None).unwrap();
    device.close().unwrap();
}

#[test]
fn compatible_presentations_retain_signed_segment_names() {
    use dcpu32_gpi::{
        device::{NativeDc, NativeDevice, PU_PELS},
        segments::{SegmentChange, SegmentStore},
    };
    let mut slot = None;
    let dc = NativeDc::default();
    let mut device = NativeDevice::unopened(&dc, &mut slot).unwrap();
    let mut segments = SegmentStore::new();
    let id = i32::MIN as u32;
    let size = Point::new(4, 3);
    let ps = device.create(size, PU_PELS).unwrap();
    assert_eq!(ps.change_segment(&mut segments, SegmentChange::Open(id)), Err(GpiError::INVALID_PARAMETER));
    device.destroy(None).unwrap();
    let ps = device.create_with_compatibility(size, PU_PELS, true).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Open(id)).unwrap();
    segments.move_to(ps, Point::new(1, 2)).unwrap();
    ps.change_segment(&mut segments, SegmentChange::Close).unwrap();
    assert_eq!(segments.native_segment_length(id), Ok(6));
    let mut bytes = [0; 6];
    assert_eq!(segments.get_data(id, &mut 0, &mut None, &mut bytes), Ok(6));
    assert_eq!(bytes, [0x21, 4, 1, 0, 2, 0]);
    ps.change_segment(&mut segments, SegmentChange::Delete(id)).unwrap();
    assert_eq!(segments.native_segment_length(id), Err(GpiError::INVALID_HANDLE));
    for name in [u32::MAX, 1, id] {
        ps.change_segment(&mut segments, SegmentChange::Open(name)).unwrap();
        ps.change_segment(&mut segments, SegmentChange::Close).unwrap();
    }
    assert_eq!(segments.segment_names(0, u32::MAX).collect::<Vec<_>>(), [1, id, u32::MAX]);
    ps.change_segment(&mut segments, SegmentChange::DeleteRange(id, 1)).unwrap();
    assert_eq!(segments.segment_names(0, u32::MAX).collect::<Vec<_>>(), [1, u32::MAX]);
    ps.change_segment(&mut segments, SegmentChange::DeleteRange(0, u32::MAX)).unwrap();
    assert_eq!(segments.segment_names(0, u32::MAX).next(), None);
    device.destroy(None).unwrap();
    let ps = device.create(size, PU_PELS).unwrap();
    assert!(!ps.allows_segment_name(i32::MIN));
    assert_eq!(ps.change_segment(&mut segments, SegmentChange::DeleteRange(1, id)), Err(GpiError::INVALID_PARAMETER));
}

#[test]
fn destroying_a_presentation_returns_a_foreign_dc_to_its_slot() {
    use dcpu32_gpi::{
        device::{NativeDc, NativeDevice, CAPS_WIDTH, GPIA_ASSOC, PU_PELS}, segments::SegmentStore, DeviceContext,
    };
    let mut pixels = vec![0; 720 * 348];
    let (own, foreign) = (NativeDc::default(), NativeDc::default());
    let (mut slot, mut foreign_slot) = (None, None);
    let mut dc = NativeDevice::new(DeviceContext::hercules(&mut pixels).unwrap(), &foreign, &mut foreign_slot).unwrap();
    let mut segments = SegmentStore::new();
    let mut ps = NativeDevice::unopened(&own, &mut slot).unwrap();
    assert!(ps.create(Point::new(4, 3), PU_PELS).unwrap().native_device_handle().is_null());
    ps.associate(Some(&foreign), &mut segments).unwrap();
    assert_eq!(dc.close(), Err(GpiError::INVALID_HANDLE));
    assert!(matches!(dc.create(Point::default(), PU_PELS | GPIA_ASSOC), Err(GpiError::INVALID_HANDLE)));
    let drawing = ps.presentation().unwrap();
    assert_eq!(drawing.native_device_handle(), foreign.handle());
    let mut size = [0; 2];
    foreign.capabilities().unwrap().query(CAPS_WIDTH, &mut size).unwrap();
    assert_eq!(size, [720, 348]);
    drawing.set_foreground(-2).unwrap();
    drawing.set_pel_at(Point::new(1, 1)).unwrap();
    ps.destroy(None).unwrap();
    let drawing = dc.create(Point::default(), PU_PELS | GPIA_ASSOC).unwrap();
    assert_eq!(drawing.pel_at(Point::new(1, 1)), Ok(Rgb::WHITE));
    dc.destroy(None).unwrap();
    ps.create(Point::new(4, 3), PU_PELS).unwrap();
    ps.associate(Some(&foreign), &mut segments).unwrap();
    drop(ps);
    dc.close().unwrap();
    assert!(foreign.capabilities().is_none());
}

#[test]
fn set_ps_changes_page_independently_of_device_and_resets_viewport() {
    use dcpu32_gpi::{device::*, segments::SegmentStore, transform::Space};
    let mut store = SegmentStore::new();
    let mut pixels = [0; 24];
    let mut ps = Gpi::new(&mut pixels, 6, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut size = Point::default();
    ps.set_ps(&mut store, Point::new(4, 3), PU_ARBITRARY | GPIF_LONG)
        .unwrap();
    ps.set_page_viewport(Rect::new(0, 0, 8, 6)).unwrap();
    assert_eq!(
        ps.convert_point(Space::Page, Space::Device, Point::new(2, 1)),
        Ok(Point::new(4, 2))
    );
    for (point, units) in [
        (Point::new(-1, 3), PU_PELS),
        (Point::default(), PU_ARBITRARY),
        (Point::default(), PU_HIMETRIC),
        (Point::default(), 0xff),
    ] {
        assert!(ps.set_ps(&mut store, point, units).is_err());
        assert_eq!(ps.page_viewport(), Rect::new(0, 0, 8, 6));
    }
    assert_eq!(ps.query_ps(&mut size), Ok(PU_ARBITRARY | GPIF_LONG));
    assert_eq!(size, Point::new(4, 3));
    ps.reset_ps(&mut store, GRES_ALL).unwrap();
    assert_eq!(ps.page_viewport(), Rect::new(0, 0, 4, 3));
    assert_eq!((ps.width(), ps.height()), (6, 4));
}

#[test]
fn hercules_full_page_sizes_use_its_physical_dimensions() {
    use dcpu32_gpi::{device::*, segments::SegmentStore};
    let mut pixels = vec![0; 720 * 348];
    let mut ps = Gpi::new_hercules(&mut pixels).unwrap();
    let mut store = SegmentStore::new();
    for (units, width, height) in [
        (PU_PELS, 720, 348),
        (PU_LOMETRIC, 2400, 1400),
        (PU_HIMETRIC, 24000, 14000),
        (PU_LOENGLISH, 945, 551),
        (PU_HIENGLISH, 9449, 5512),
        (PU_TWIPS, 13606, 7937),
    ] {
        ps.set_ps(&mut store, Point::default(), units).unwrap();
        let mut size = Point::default();
        assert_eq!(ps.query_ps(&mut size), Ok(units | GPIF_LONG));
        assert_eq!(size, Point::new(width, height));
        assert_eq!(
            ps.pick_aperture_size(),
            Point::new(1 + 13 * width / 720, 1 + 13 * height / 348)
        );
        assert_eq!(ps.page_viewport(), Rect::new(0, 0, 720, 348));
    }
}

#[test]
fn gre_entry6_sets_page_geometry_by_ordinal() {
    use dcpu32_gpi::{device::*, pmgre};
    let mut pixels = [0; 24];
    let mut ps = Gpi::new(&mut pixels, 6, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let entry = pmgre::resolve_entry6(16).unwrap();
    ps.set_position(Point::new(2, 1)).unwrap();
    assert_eq!(entry(&mut ps, PU_ARBITRARY, 3, 2, 0, 0x4084), Ok(1));
    for (width, height, reserved) in [(7, 4, 1), (-1, 4, 0), (7, u32::MAX, 0)] {
        assert!(entry(&mut ps, PU_PELS, width, height, reserved, 0x4084).is_err());
    }
    let mut size = Point::default();
    assert_eq!(ps.query_ps(&mut size), Ok(PU_ARBITRARY | GPIF_LONG));
    assert_eq!(size, Point::new(3, 2));
    assert_eq!(ps.page_viewport(), Rect::new(0, 0, 3, 2));
    assert_eq!(ps.position(), Point::new(2, 1));
}

#[test]
fn gre_convert_validates_entire_requested_prefix() {
    use dcpu32_gpi::pmgre::gre_entry7_convert;
    let mut pixels = [0; 24];
    let mut ps = Gpi::new(&mut pixels, 6, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_page_viewport(Rect::new(1, 0, 13, 8)).unwrap();
    let original = [Point::new(2, 1), Point::new(i32::MAX, 1)];
    let mut pts = original;
    for (from, to, count, reserved, selector) in [
        (4, 5, 2, 0, 0x4096),
        (0, 5, 1, 0, 0x4096),
        (4, 6, 1, 0, 0x4096),
        (4, 5, -1, 0, 0x4096),
        (4, 5, 3, 0, 0x4096),
        (4, 5, 1, 1, 0x4096),
        (4, 5, 1, 0, 0),
    ] {
        assert!(gre_entry7_convert(&ps, from, to, &mut pts, count, reserved, selector).is_err());
        assert_eq!(pts, original);
    }
    assert_eq!(gre_entry7_convert(&ps, 4, 5, &mut pts, 1, 0, 0x4096), Ok(1));
    assert_eq!(pts, [Point::new(5, 2), original[1]]);
}

#[test]
fn default_character_box_uses_inclusive_world_coordinates() {
    use dcpu32_gpi::{device::CAPS_GRAPHICS_CHAR_WIDTH, transform::MatrixMode};
    let mut pixels = [0; 200];
    let mut ps = Gpi::new(&mut pixels, 20, 10, &[Rgb::BLACK]).unwrap();
    let mut cell = [0; 2];
    ps.query_device_caps(CAPS_GRAPHICS_CHAR_WIDTH, &mut cell)
        .unwrap();
    assert_eq!(cell, [9, 14]);
    assert_eq!(ps.query_def_char_box(), Ok(Point::new(9, 14)));
    ps.set_page_viewport(Rect::new(2, 4, 12, 9)).unwrap();
    assert_eq!(ps.query_def_char_box(), Ok(Point::new(17, 27)));
    ps.set_model_transform(&[2 << 16], MatrixMode::Replace)
        .unwrap();
    assert_eq!(ps.query_def_char_box(), Ok(Point::new(9, 27)));
    ps.set_model_transform(&[0], MatrixMode::Replace).unwrap();
    assert_eq!(ps.query_def_char_box(), Err(GpiError::INVALID_PARAMETER));
}

#[test]
fn os2_11_character_direction_and_packed_font_attributes() {
    use dcpu32_gpi::pmgre::{gre_entry6_query, gre_entry7};
    let mut pixels = [0; 1];
    let mut ps = Gpi::new(&mut pixels, 1, 1, &[Rgb::BLACK]).unwrap();
    assert_eq!(ps.char_direction(), 0);
    for dir in [2, 3, 4, 0, 1] {
        ps.set_char_direction(dir).unwrap();
        assert_eq!(ps.char_direction(), dir);
    }
    for dir in [-1, 5, 65537] {
        assert!(ps.set_char_direction(dir).is_err());
    }
    let mut store = dcpu32_gpi::segments::SegmentStore::new();
    assert_eq!(store.query_char_direction(&ps), Ok(1));
    store.open(1).unwrap();
    assert!(store.query_char_direction(&ps).is_err());
    store.close().unwrap();
    assert_eq!(store.query_char_direction(&ps), Ok(1));
    let mut bundle = [0xab; 42];
    assert_eq!(
        gre_entry6_query(&ps, 2, 0x210, &mut bundle, 0, 0x4217),
        Ok(0x1ff)
    );
    assert_eq!(&bundle[12..14], &[0, 0]);
    assert_eq!(&bundle[40..42], &[1, 0]);
    assert!(bundle[14..40].iter().all(|&b| b == 0xab));
    let before = bundle;
    assert!(gre_entry6_query(&ps, 2, 0x210, &mut bundle[..41], 0, 0x4217).is_err());
    assert_eq!(bundle, before);
    assert_eq!(gre_entry7(&mut ps, 2, 0x210, 0x210, &[], 0, 0x4218), Ok(1));
    assert_eq!(ps.char_direction(), 0);
    let mut defaults = [0; 42];
    assert_eq!(gre_entry6_query(&ps, 2, 0x200, &mut defaults, 0, 0x4217), Ok(0x3ff));
    assert_eq!(&defaults[40..42], &[1, 0]);
    bundle[12] = 7;
    assert!(gre_entry7(&mut ps, 2, 0, 0x210, &bundle, 0, 0x4218).is_err());
    assert_eq!(ps.char_set(), 0);
}

#[test]
fn character_shear_uses_signed_bundle_fields_and_restores_with_ps() {
    use dcpu32_gpi::pmgre::{gre_entry6_query, gre_entry7};
    let mut surface = [0];
    let mut ps = Gpi::new(&mut surface, 1, 1, &[Rgb::BLACK]).unwrap();
    let mut store = dcpu32_gpi::segments::SegmentStore::new();
    let shear = Point::new(-65537, 131073);
    ps.set_char_shear(shear).unwrap();
    ps.save().unwrap();
    let mut bundle = [0xab; 42];
    assert_eq!(gre_entry6_query(&ps, 2, 0x100, &mut bundle, 0, 0x4217).unwrap() & 0x100, 0);
    assert_eq!(&bundle[32..36], &shear.x.to_le_bytes());
    assert_eq!(&bundle[36..40], &shear.y.to_le_bytes());
    assert!(bundle[..32].iter().chain(&bundle[40..]).all(|&b| b == 0xab));
    assert!(ps.set_char_shear(Point::new(1, 0)).is_err());
    assert_eq!(ps.char_shear(), shear);
    ps.set_char_shear(Point::default()).unwrap();
    assert_eq!(ps.char_shear(), Point::new(0, 1));
    ps.restore(-1).unwrap();
    assert_eq!(store.query_char_shear(&ps), Ok(shear));
    store.open(1).unwrap();
    assert!(store.query_char_shear(&ps).is_err());
    assert!(gre_entry7(&mut ps, 2, 0, 0x100, &bundle[..39], 0, 0x4218).is_err());
    assert_eq!(ps.char_shear(), shear);
}

#[test]
fn stroke_uses_the_selected_join_at_interior_and_closing_vertices() {
    for closed in [false, true] {
        for join in 1..=3 {
            let mut pixels = [0; 32 * 32];
            let mut ps = Gpi::new(&mut pixels, 32, 32, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
            ps.set_line_width_geom(11).unwrap();
            ps.set_line_end(1).unwrap();
            ps.set_line_join(join).unwrap();
            let corner = Point::new(16, 16);
            let left = Point::new(4, 16);
            let top = Point::new(16, 28);
            ps.begin_path(1).unwrap();
            if closed {
                ps.set_position(corner).unwrap();
                ps.poly_line(&[top, left]).unwrap();
                ps.close_figure().unwrap();
            } else {
                ps.set_position(left).unwrap();
                ps.poly_line(&[corner, corner, top]).unwrap();
            }
            ps.end_path().unwrap();
            ps.stroke_path(1, 0).unwrap();
            for (p, lit) in [(Point::new(18, 14), true), (Point::new(20, 13), join != 1),
                             (Point::new(21, 11), join == 3), (Point::new(22, 10), false)] {
                assert_eq!(ps.pel_at(p).unwrap() == Rgb::WHITE, lit, "{join} {closed} {p:?}");
            }
        }
    }
}

#[test]
fn line_join_round_trips_through_the_gre_bundle_and_saved_ps() {
    let mut surface = [0; 1];
    let mut ps = Gpi::new(&mut surface, 1, 1, &[Rgb::BLACK]).unwrap();
    let mut store = dcpu32_gpi::segments::SegmentStore::new();
    assert_eq!(store.query_line_join(&ps), Ok(1));
    ps.set_line_join(3).unwrap();
    ps.save().unwrap();
    ps.set_line_join(0).unwrap();
    ps.restore(-1).unwrap();
    let mut bundle = [0xaa; 26];
    assert_eq!(ps.query_attrs(1, 0x100, &mut bundle).unwrap() & 0x100, 0);
    assert_eq!(&bundle[24..], &[3, 0]);
    assert!(bundle[..24].iter().all(|&b| b == 0xaa));
    for n in [-1, 4, 65537] {
        assert!(ps.set_line_join(n).is_err());
    }
    assert_eq!(store.query_line_join(&ps), Ok(3));
    store.open(1).unwrap();
    assert!(store.query_line_join(&ps).is_err());
}

#[test]
fn acute_mitre_falls_back_to_the_bevel_footprint() {
    fn draw(join: i32, rise: i32) -> Vec<u8> {
        let mut pixels = vec![0; 96 * 40];
        let mut ps = Gpi::new(&mut pixels, 96, 40, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        ps.set_line_width_geom(7).unwrap();
        ps.set_line_join(join).unwrap();
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(8, 15)).unwrap();
        ps.poly_line(&[Point::new(52, 15), Point::new(8, 15 + rise)]).unwrap();
        ps.end_path().unwrap();
        ps.stroke_path(1, 0).unwrap();
        pixels
    }
    assert_eq!(draw(3, 5), draw(1, 5));
    assert_ne!(draw(3, 14), draw(1, 14));
}

#[test]
fn modified_path_preserves_stroke_geometry_for_fill_and_clip() {
    use dcpu32_gpi::path::{ClipPath, FillMode, MPATH_STROKE};
    fn render(operation: u8) -> Vec<u8> {
        let mut pixels = vec![0; 24 * 24];
        let mut clip = ClipPath::default();
        let colors = [Rgb::BLACK, Rgb::WHITE, Rgb::new(0, 255, 0)];
        let mut ps = Gpi::new(&mut pixels, 24, 24, &colors).unwrap();
        ps.set_logical_color(31, colors[2]).unwrap();
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(4, 4)).unwrap();
        ps.poly_line(&[Point::new(16, 16), Point::new(16, 4), Point::new(4, 16)]).unwrap();
        assert!(ps.modify_path(1, MPATH_STROKE).is_err());
        ps.end_path().unwrap();
        ps.set_line_width_geom(5).unwrap();
        ps.set_line_end(2).unwrap();
        ps.set_line_join(3).unwrap();
        ps.set_foreground(31).unwrap();
        if operation != 0 {
            assert!(ps.modify_path(2, MPATH_STROKE).is_err());
            assert!(ps.modify_path(1, 0).is_err());
            ps.modify_path(1, MPATH_STROKE).unwrap();
            assert!(ps.pixels().iter().all(|&pel| pel == 0));
            ps.set_line_width_geom(0).unwrap();
            ps.set_line_end(1).unwrap();
            ps.set_line_join(1).unwrap();
        }
        ps.set_foreground(-2).unwrap();
        match operation {
            0 => ps.stroke_path(1, 0).unwrap(),
            1 => ps.fill_path(1, FillMode::Alternate).unwrap(),
            2 => ps.fill_path(1, FillMode::Winding).unwrap(),
            _ => {
                ps.set_clip_path(1, FillMode::Alternate, Some(&mut clip)).unwrap();
                for y in 0..24 {
                    for x in 0..24 {
                        ps.set_pel_at(Point::new(x, y)).unwrap();
                    }
                }
            }
        }
        assert!(ps.fill_path(1, FillMode::Alternate).is_err());
        pixels
    }
    let direct = render(0);
    assert!(direct.contains(&1));
    for operation in 1..=3 {
        assert_eq!(render(operation), direct);
    }
}

#[test]
fn repeated_modify_path_strokes_boundaries_and_leaves_the_interior_open() {
    use dcpu32_gpi::{
        device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS},
        path::{ClipPath, FillMode, MPATH_STROKE},
        segments::SegmentStore, DCTL_BOUNDARY,
    };
    let segments = SegmentStore::new();
    let mut surfaces = [[0; 40 * 32]; 3];
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let outline = |ps: &mut Gpi<'_>| {
        ps.set_line_end(2).unwrap();
        ps.set_line_width_geom(9).unwrap();
        ps.begin_path(1).unwrap();
        ps.set_position(Point::new(10, 20)).unwrap();
        ps.line(Point::new(30, 20)).unwrap();
        ps.end_path().unwrap();
        ps.modify_path(1, MPATH_STROKE).unwrap();
        ps.set_line_width_geom(3).unwrap();
        ps.set_foreground(-2).unwrap();
    };
    for (i, pixels) in surfaces.iter_mut().enumerate() {
        let mut clip = ClipPath::default();
        let mut ps = Gpi::new(pixels, 40, 32, &colors).unwrap();
        ps.set_draw_control(&segments, DCTL_BOUNDARY, 1).unwrap();
        outline(&mut ps);
        if i == 1 {
            ps.modify_path(1, MPATH_STROKE).unwrap();
            ps.set_clip_path(1, FillMode::Winding, Some(&mut clip)).unwrap();
            for y in 0..32 {
                for x in 0..40 {
                    ps.set_pel_at(Point::new(x, y)).unwrap();
                }
            }
        } else {
            if i == 0 {
                ps.modify_path(1, MPATH_STROKE).unwrap();
                ps.fill_path(1, FillMode::Winding).unwrap();
            } else {
                assert_eq!(ps.stroke_path(1, 1), Err(GpiError::INVALID_PARAMETER));
                ps.stroke_path(1, 0).unwrap();
            }
            assert_eq!(ps.fill_path(1, FillMode::Winding), Err(GpiError::INVALID_PARAMETER));
            assert_eq!(ps.position(), Point::new(30, 20));
            assert_eq!(ps.query_boundary_data(), Ok(Rect::new(3, 13, 35, 25)));
            assert_eq!(ps.pel_at(Point::new(20, 20)), Ok(Rgb::BLACK));
            assert_eq!(ps.pel_at(Point::new(20, 15)), Ok(Rgb::WHITE));
            assert_eq!(ps.pel_at(Point::new(20, 24)), Ok(Rgb::WHITE));
        }
    }
    assert_eq!(surfaces[0], surfaces[1]);
    assert_eq!(surfaces[0], surfaces[2]);

    for stroke in [false, true] {
        let mut storage = [0; 2048];
        let device = NativeDc::default();
        let mut slot = None;
        let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
        let size = Point::new(40, 32);
        dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
        let recording = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
        outline(recording);
        if stroke {
            recording.stroke_path(1, 0).unwrap();
        } else {
            recording.modify_path(1, MPATH_STROKE).unwrap();
            recording.fill_path(1, FillMode::Winding).unwrap();
        }
        dc.destroy(None).unwrap();
        dc.close().unwrap();
        let met = dc.close_metafile().unwrap();
        let mut actual = [0; 40 * 32];
        let mut replay = Gpi::new(&mut actual, 40, 32, &colors).unwrap();
        met.play(&mut replay, &mut [0; 512]).unwrap();
        assert_eq!(replay.pixels(), &surfaces[0]);
    }
}

#[test]
fn palette_realization_changes_displayed_pels_and_preserves_logical_entries() {
    use dcpu32_gpi::{color::{ColorFormat, INDEX, REALIZABLE, REALIZED}, device::CAPS_COLOR_TABLE_SUPPORT, pmgre};
    let defaults = [Rgb::BLACK, Rgb::WHITE];
    let mut registers = [Rgb::BLACK; 2];
    let mut pixels = [0, 1];
    let mut ps = Gpi::new_with_programmable_palette(&mut pixels, 2, 1, &defaults, &mut registers).unwrap();
    let mut caps = [0];
    ps.query_device_caps(CAPS_COLOR_TABLE_SUPPORT, &mut caps).unwrap();
    assert_eq!(caps, [8]);
    let gre = pmgre::resolve_entry3(13).unwrap();
    assert!(pmgre::resolve_entry3(12).is_none());
    assert!(ps.realize_color_table().is_err());
    let red = Rgb::new(240, 16, 8);
    ps.create_log_color_table(REALIZABLE, ColorFormat::Indexed, 0, &[24, 0xf01008]).unwrap();
    ps.save().unwrap();
    assert_eq!(ps.query_rgb_color(REALIZED, 24), Ok(red));
    assert_ne!(ps.query_rgb_color(0, 24), Ok(red));
    let mut preview = [0; 4];
    ps.query_real_colors(INDEX | REALIZED, 0, &mut preview).unwrap();
    assert_eq!(preview, [0, 0, 24, 0xf01008]);
    assert_eq!(ps.device_palette(), &defaults);
    assert!(gre(&mut ps, 1, pmgre::REALIZE_COLOR_TABLE).is_err());
    gre(&mut ps, 0, pmgre::REALIZE_COLOR_TABLE).unwrap();
    assert_eq!(ps.pixels(), &[0, 1]);
    assert_eq!(ps.pel_at(Point::new(1, 0)), Ok(red));
    ps.restore(-1).unwrap();
    assert_eq!(ps.logical_color(24).nearest, red);
    ps.set_foreground(24).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    assert_eq!(ps.pixels(), &[1, 1]);
    ps.unrealize_color_table().unwrap();
    assert_eq!(ps.logical_color(24).rgb, red);
    assert_eq!(ps.pel_at(Point::default()), Ok(Rgb::WHITE));
    assert_eq!(ps.pixels(), &[1, 1]);
    assert!(ps.unrealize_color_table().is_err());
    drop(ps);
    assert_eq!(registers, defaults);
}

#[test]
fn device_mask_visits_covered_pels_in_row_order_across_wide_tiles() {
    const WIDTH: usize = 4100;
    let mut surface = vec![1; WIDTH * 3];
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut ps = Gpi::new(&mut surface, WIDTH as u32, 3, &palette).unwrap();
    ps.set_clip(Rect::new(1, 0, WIDTH as i32, 2)).unwrap();
    let mut calls = 0;
    ps.draw_device_mask(Rect::new(0, 0, WIDTH as i32, 3), |point| {
        assert_eq!(point, Point::new(1 + (calls % (WIDTH - 1)) as i32, (calls / (WIDTH - 1)) as i32));
        calls += 1;
        (point.x & 2 != 0, point.x & 1 != 0)
    }).unwrap();
    assert_eq!(calls, 2 * (WIDTH - 1));
    for (index, &pel) in ps.pixels().iter().enumerate() {
        let x = index % WIDTH;
        let visible = x != 0 && index / WIDTH != 0;
        let expected = if visible { u8::from(matches!(x % 4, 1 | 2)) } else { 1 };
        assert_eq!(pel, expected, "index {index}");
    }
}

#[test]
fn erase_obeys_field_and_region_but_ignores_path_and_viewing_limits() {
    use dcpu32_gpi::{path::{ClipPath, FillMode}, region::Region};
    let shape = Region::from_rects(&[Rect::new(1, 0, 5, 2), Rect::new(4, 2, 8, 4)]).unwrap();
    let mut clip = ClipPath::default();
    let mut surface = [0; 8 * 4];
    let mut ps = Gpi::new(&mut surface, 8, 4, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.begin_path(1).unwrap();
    ps.set_position(Point::new(0, 0)).unwrap();
    ps.draw_box(Point::new(2, 2), BoxStyle::Frame).unwrap();
    ps.end_path().unwrap();
    ps.set_clip_path(1, FillMode::Alternate, Some(&mut clip)).unwrap();
    ps.set_clip(Rect::new(0, 0, 7, 4)).unwrap();
    ps.set_clip_region(Some(&shape));
    ps.set_graphics_field(Rect::new(2, 0, 8, 4)).unwrap();
    ps.set_viewing_limits(Some(Rect::new(0, 0, 1, 1))).unwrap();
    ps.set_logical_color(0, Rgb::WHITE).unwrap();
    ps.set_background(-1).unwrap();
    ps.set_mix(MixMode::Leave);
    ps.erase();
    for y in 0..4 {
        for x in 0..8 {
            let cleared = (y < 2 && (2..5).contains(&x)) || (y >= 2 && (4..7).contains(&x));
            assert_eq!(ps.pixels()[(3-y)*8+x], u8::from(cleared), "({x},{y})");
        }
    }
    assert_eq!(ps.viewing_limits(), Some(Rect::new(0, 0, 1, 1)));
    assert!(!ps.point_visible(Point::new(4, 3)).unwrap());
    // In direct RGB mode CLR_BACKGROUND is RGB zero, regardless of the old indexed table.
    ps.set_rgb_mode(true);
    ps.erase();
    assert!(ps.pixels().iter().all(|&pel| pel == 0));
}

#[test]
fn display_control_suppresses_raster_output_and_preserves_pen_and_erase() {
    use dcpu32_gpi::{bitmap::Compression, device::{GRES_ATTRS, GRES_SEGMENTS}, segments::SegmentStore, DCTL_DISPLAY};
    let mut store = SegmentStore::new();
    let mut surface = [0; 4];
    let mut ps = Gpi::new(&mut surface, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    assert_eq!(ps.query_draw_control(DCTL_DISPLAY), Ok(1));
    store.open(1).unwrap();
    assert!(ps.set_draw_control(&store, DCTL_DISPLAY, 0).is_err());
    store.close().unwrap();
    ps.begin_path(1).unwrap();
    assert!(ps.set_draw_control(&store, DCTL_DISPLAY, 0).is_err());
    ps.end_path().unwrap();
    assert!(ps.set_draw_control(&store, DCTL_DISPLAY, 2).is_err());
    assert_eq!(ps.query_draw_control(DCTL_DISPLAY), Ok(1));
    ps.set_draw_control(&store, DCTL_DISPLAY, 0).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.line(Point::new(3, 0)).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    ps.bit_blt(None, &[Point::default(), Point::new(4, 1)], 0xff, Compression::Ignore).unwrap();
    assert_eq!(ps.position(), Point::new(3, 0));
    assert_eq!(ps.pixels(), &[0; 4]);
    ps.set_logical_color(0, Rgb::WHITE).unwrap();
    ps.erase();
    assert_eq!(ps.pixels(), &[1; 4]);
    ps.reset_ps(&mut store, GRES_ATTRS).unwrap();
    assert_eq!(ps.query_draw_control(DCTL_DISPLAY), Ok(0));
    ps.reset_ps(&mut store, GRES_SEGMENTS).unwrap();
    assert_eq!(ps.query_draw_control(DCTL_DISPLAY), Ok(1));
}

#[test]
fn erase_control_clears_once_for_each_retained_draw() {
    use dcpu32_gpi::{segments::{Element, SegmentAttr, SegmentStore}, DCTL_DISPLAY, DCTL_ERASE};
    let mut store = SegmentStore::new();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    for x in [1, 2] {
        store.open(x).unwrap();
        store.record(Element::Pel(Point::new(x as i32, 0))).unwrap();
        store.close().unwrap();
    }
    let mut surface = [1; 4];
    let mut ps = Gpi::new(&mut surface, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    assert_eq!(ps.query_draw_control(DCTL_ERASE), Ok(0));
    ps.set_draw_control(&store, DCTL_ERASE, 1).unwrap();
    assert!(store.draw_segment(3, &mut ps).is_err());
    assert!(store.draw_from(3, 2, &mut ps).is_err());
    assert_eq!(ps.pixels(), &[1; 4]);
    store.draw_chain(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 1, 0]);
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 1, 0]);
    store.draw_from(1, 1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 0, 0]);
    ps.set_pel_at(Point::default()).unwrap();
    ps.set_clip(Rect::new(1, 0, 4, 1)).unwrap();
    ps.set_draw_control(&store, DCTL_DISPLAY, 0).unwrap();
    store.draw_chain(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 0, 0]);
}

#[test]
fn erased_dynamic_segment_can_be_removed_after_repeated_draw() {
    use dcpu32_gpi::{segments::{Element, SegmentAttr, SegmentStore}, DCTL_DYNAMIC, DCTL_ERASE};
    let mut store = SegmentStore::new();
    store.open(1).unwrap();
    store.record(Element::Pel(Point::default())).unwrap();
    store.close().unwrap();
    store.set_segment_attr(1, SegmentAttr::Dynamic, true).unwrap();
    let mut surface = [0; 2];
    let mut ps = Gpi::new(&mut surface, 2, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.set_draw_control(&store, DCTL_DYNAMIC, 1).unwrap();
    ps.set_draw_control(&store, DCTL_ERASE, 1).unwrap();
    for _ in 0..2 {
        store.draw_chain(&mut ps).unwrap();
        assert_eq!(ps.pixels(), &[1, 0]);
    }
    store.remove_dynamics(1, 1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 0]);
}

#[test]
fn partial_erase_forgets_the_drawn_dynamic_segment() {
    use dcpu32_gpi::{pmgre, segments::{Element, SegmentAttr, SegmentStore}, DCTL_ERASE};

    for (automatic, remove_first) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut pixels = [0; 5];
        let mut ps = Gpi::new(&mut pixels, 5, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        let mut store = SegmentStore::new();
        ps.set_foreground(-2).unwrap();
        store.open(1).unwrap();
        store.record(Element::Pel(Point::new(1, 0))).unwrap();
        store.record(Element::Pel(Point::new(3, 0))).unwrap();
        store.close().unwrap();
        store.set_segment_attr(1, SegmentAttr::Dynamic, true).unwrap();

        store.draw_dynamics(&mut ps).unwrap();
        assert_eq!(ps.pixels(), &[0, 1, 0, 1, 0]);
        let full = ps.graphics_field();
        ps.set_graphics_field(Rect::new(0, 0, 2, 1)).unwrap();
        if automatic {
            ps.set_draw_control(&store, DCTL_ERASE, 1).unwrap();
            store.draw_chain(&mut ps).unwrap();
        } else {
            assert_eq!(pmgre::gre_entry3(&mut ps, 0, pmgre::ERASE), Ok(1));
        }
        ps.set_graphics_field(full).unwrap();
        let after_erase = [0, 0, 0, 1, 0];
        assert_eq!(ps.pixels(), &after_erase);
        if remove_first {
            store.remove_dynamics(1, 1, &mut ps).unwrap();
            assert_eq!(ps.pixels(), &after_erase);
        }
        store.draw_dynamics(&mut ps).unwrap();
        assert_eq!(ps.pixels(), &[0, 1, 0, 0, 0]);
        store.remove_dynamics(1, 1, &mut ps).unwrap();
        assert_eq!(ps.pixels(), &after_erase);
    }
}

#[test]
fn draw_control_refreshes_dynamics_after_the_selected_static_segments() {
    use dcpu32_gpi::{segments::{Element, SegmentAttr, SegmentStore}, DCTL_DYNAMIC};
    let mut store = SegmentStore::new();
    let mut surface = [0; 3];
    let mut ps = Gpi::new(&mut surface, 3, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    store.open(1).unwrap();
    store.record(Element::Pel(Point::new(0, 0))).unwrap();
    store.record(Element::Pel(Point::new(1, 0))).unwrap();
    store.close().unwrap();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.open(2).unwrap();
    store.record(Element::Pel(Point::new(0, 0))).unwrap();
    store.close().unwrap();
    assert_eq!(ps.query_draw_control(DCTL_DYNAMIC), Ok(0));
    store.draw_chain(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 0]);
    store.draw_dynamics(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 0]);
    ps.set_draw_control(&store, DCTL_DYNAMIC, 1).unwrap();
    store.draw_chain(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 0]);
    store.draw_from(2, 2, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 0]);
    store.draw_segment(2, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 1, 0]);
    store.remove_dynamics(1, 1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 0, 0]);
}

#[test]
fn individual_draw_and_static_calls_do_not_activate_dynamic_xor() {
    use dcpu32_gpi::{segments::{Element, SegmentAttr, SegmentStore}, transform::{MatrixLf, MatrixMode}};
    let mut store = SegmentStore::new();
    let mut surface = [1, 1, 0];
    let mut ps = Gpi::new(&mut surface, 3, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    store.set_initial_segment_attr(SegmentAttr::Chained, false);
    store.open(2).unwrap();
    store.record(Element::Pel(Point::new(1, 0))).unwrap();
    store.close().unwrap();
    store.set_initial_segment_attr(SegmentAttr::Chained, true);
    store.open(1).unwrap();
    store.record(Element::Pel(Point::new(0, 0))).unwrap();
    store.record_segment_call(2, &MatrixLf::IDENTITY.0, MatrixMode::Replace, &mut ps).unwrap();
    store.close().unwrap();
    store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    store.open(3).unwrap();
    store.record_segment_call(2, &MatrixLf::IDENTITY.0, MatrixMode::Replace, &mut ps).unwrap();
    store.close().unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    store.draw_segment(2, &mut ps).unwrap();
    store.draw_chain(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 0]);
    store.remove_dynamics(1, 1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 0]);
    store.draw_dynamics(&mut ps).unwrap();
    assert_eq!(ps.pixels(), &[0, 0, 0]);
    store.remove_dynamics(1, 1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), &[1, 1, 0]);
}

#[test]
fn create_bitmap_copies_scanlines_and_palette_before_returning() {
    use dcpu32_gpi::bitmap::{BitmapInfo, Compression};
    let mut surface = [0; 4];
    let colors = [Rgb::BLACK, Rgb::WHITE, Rgb::new(0, 0, 255)];
    let mut ps = Gpi::new(&mut surface, 2, 2, &colors).unwrap();
    let corners = [Point::default(), Point::new(2, 2), Point::default(), Point::new(2, 2)];
    for bits in [1, 4, 8, 24] {
        let format = BitmapInfo { width: 2, height: 2, bits };
        let mut bytes = [0u8; 16];
        let mut table = [Rgb::BLACK; 256];
        table[..3].copy_from_slice(&colors);
        match bits {
            1 => {
                bytes[0] = 0x80;
                bytes[4] = 0x40;
            }
            4 => {
                bytes[0] = 0x10;
                bytes[4] = 0x02;
            }
            8 => {
                bytes[0] = 1;
                bytes[5] = 2;
            }
            _ => {
                bytes[..3].fill(255);
                bytes[11] = 255; // Blue in the upper-right BGR triple.
            }
        }
        let mut backing = [0; 16];
        let mut entries = [Rgb::BLACK; 256];
        let bitmap = ps.create_bitmap(format, Some((&bytes, &table)), &mut backing, &mut entries).unwrap();
        bytes.fill(0);
        table.fill(Rgb::BLACK);
        ps.erase();
        ps.set_foreground(-2).unwrap();
        ps.set_background(0).unwrap();
        ps.wc_bit_blt(Some(&bitmap), &corners, 0xcc, Compression::Ignore).unwrap();
        assert_eq!(ps.pixels(), &[0, if bits == 1 { 1 } else { 2 }, 1, 0], "{bits} bpp");
    }
}

#[test]
fn create_bitmap_validates_both_inputs_before_writing() {
    use dcpu32_gpi::bitmap::BitmapInfo;
    let mut surface = [0];
    let ps = Gpi::new(&mut surface, 1, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let format = BitmapInfo { width: 1, height: 1, bits: 1 };
    let mut backing = [0x55; 5];
    let mut entries = [Rgb::WHITE; 3];
    for init in [(&[0; 3][..], &[Rgb::BLACK; 2][..]), (&[0; 4][..], &[][..])] {
        assert!(ps.create_bitmap(format, Some(init), &mut backing, &mut entries).is_err());
        assert_eq!(backing, [0x55; 5]);
        assert_eq!(entries, [Rgb::WHITE; 3]);
    }
    assert!(ps.create_bitmap(format, None, &mut backing[..3], &mut entries).is_err());
    assert!(ps.create_bitmap(format, None, &mut backing, &mut entries[..1]).is_err());
    let bitmap = ps.create_bitmap(format, None, &mut backing, &mut entries).unwrap();
    assert_eq!(bitmap.parameters(), format);
    assert_eq!(backing, [0, 0, 0, 0, 0x55]);
    assert_eq!(entries, [Rgb::BLACK, Rgb::WHITE, Rgb::WHITE]);
}

#[test]
fn delete_bitmap_rejects_invalid_calls_without_losing_the_handle() {
    use dcpu32_gpi::{
        bitmap::{delete_bitmap, Bitmap, BitmapInfo},
        pmgre::{gre_entry3_delete_bitmap, DELETE_BITMAP},
    };
    let format = BitmapInfo { width: 1, height: 1, bits: 1 };
    let mut handle = Some(Bitmap::new(format, &[], &[0; 4]).unwrap());
    assert_eq!(gre_entry3_delete_bitmap(&mut handle, 1, DELETE_BITMAP), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(gre_entry3_delete_bitmap(&mut handle, 0, 0), Err(GpiError::UNSUPPORTED));
    assert_eq!(handle.as_ref().unwrap().parameters(), format);
    delete_bitmap(&mut handle).unwrap();
    assert!(handle.is_none());
    assert_eq!(delete_bitmap(&mut handle), Err(GpiError::INVALID_HANDLE));
}

#[test]
fn memory_dc_default_marker_box_draws_the_original_ega_symbols() {
    use dcpu32_gpi::{bitmap::BitmapInfo, device::{GRES_ATTRS, PU_PELS}, metafile::CoordinateFormat::PcShort};
    use dcpu32_gpi::segments::SegmentStore;
    use dcpu32_gpi::transform::MatrixMode;

    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut scratch = [0; 121];
    let mut scans = [0; 4 * 11];
    let mut palette = colors;
    let mut ps = Gpi::new_memory(&mut scratch, 11, 11, &colors).unwrap();
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 11, height: 11, bits: 1 }, None, &mut scans, &mut palette,
    ).unwrap());
    let mut segments = SegmentStore::new();
    ps.set_ps(&mut segments, Point::default(), PU_PELS).unwrap();
    ps.set_bitmap(&mut bitmap).unwrap();
    let default = (9 << 16, 9 << 16);
    assert_eq!(ps.marker_box(), default);
    ps.set_marker_box(3 << 16, 3 << 16).unwrap();
    ps.reset_ps(&mut segments, GRES_ATTRS).unwrap();
    assert_eq!(ps.marker_box(), default);
    ps.set_marker_box(3 << 16, 3 << 16).unwrap();
    segments.put_data(PcShort, &[0x37, 4, 0, 0, 5, 0], &mut 0, &mut ps).unwrap();
    assert_eq!(ps.marker_box(), (0, 5 << 16));
    ps.reset_ps(&mut segments, GRES_ATTRS).unwrap();
    assert_eq!(ps.marker_box(), default);
    ps.set_foreground(-2).unwrap();
    // Pels sampled in an EGA memory DC on OS/2 4.99, most significant pel at left.
    let rows = [
        [0x101, 0x082, 0x044, 0x028, 0x010, 0x028, 0x044, 0x082, 0x101],
        [0x010, 0x010, 0x010, 0x010, 0x1ff, 0x010, 0x010, 0x010, 0x010],
        [0x010, 0x028, 0x044, 0x082, 0x101, 0x082, 0x044, 0x028, 0x010],
        [0x1ff, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x101, 0x1ff],
        [0x010, 0x038, 0x1ff, 0x0fe, 0x07c, 0x0fe, 0x1ff, 0x038, 0x010],
        [0x010, 0x0d6, 0x0fe, 0x07c, 0x1ff, 0x07c, 0x0fe, 0x0d6, 0x010],
        [0x010, 0x038, 0x07c, 0x0fe, 0x1ff, 0x0fe, 0x07c, 0x038, 0x010],
        [0x1ff; 9],
        [0, 0, 0, 0x038, 0x038, 0x038, 0, 0, 0],
        [0, 0, 0x038, 0x06c, 0x044, 0x06c, 0x038, 0, 0],
    ];
    for (index, mask) in rows.iter().enumerate() {
        let symbol = (index + 1) as u8;
        ps.erase();
        ps.set_marker(symbol).unwrap();
        ps.marker(Point::new(5, 5)).unwrap();
        for y in 0..11 {
            for x in 0..11 {
                let lit = (1..=9).contains(&x) && (1..=9).contains(&y)
                    && mask[(9 - y) as usize] & (1 << (9 - x)) != 0;
                let color = if lit { Rgb::WHITE } else { Rgb::BLACK };
                assert_eq!(ps.pel_at(Point::new(x, y)), Ok(color), "marker {symbol} at ({x}, {y})");
            }
        }
    }
    ps.erase();
    ps.set_marker(5).unwrap();
    ps.set_marker_box(-1, 5 << 16).unwrap();
    assert_eq!(ps.marker_box(), (-1, 5 << 16));
    ps.set_model_transform(
        &[0, 2 << 16, 0, -(2 << 16), 0, 0, 15, -5, 1],
        MatrixMode::Replace,
    ).unwrap();
    ps.marker(Point::new(5, 5)).unwrap();
    ps.set_model_transform(&[], MatrixMode::Replace).unwrap();
    for y in 0..11 {
        for x in 0..11 {
            let lit = (1..=9).contains(&x) && (1..=9).contains(&y)
                && rows[4][(9 - y) as usize] & (1 << (9 - x)) != 0;
            let color = if lit { Rgb::WHITE } else { Rgb::BLACK };
            assert_eq!(ps.pel_at(Point::new(x, y)), Ok(color), "transformed marker at ({x}, {y})");
        }
    }

    ps.erase();
    ps.set_marker(64).unwrap();
    ps.set_background(-2).unwrap();
    ps.set_back_mix(2);
    ps.marker(Point::new(5, 5)).unwrap();
    assert_eq!(ps.pixels().iter().filter(|&&pel| pel != 0).count(), 81);
}

#[test]
fn memory_dc_uses_os2_line_masks_and_keeps_fractional_phase() {
    use dcpu32_gpi::{bitmap::BitmapInfo, segments::SegmentStore, LineStyle};
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut scratch = [0; 32 * 16];
    let mut scans = [0; 4 * 16];
    let mut palette = colors;
    let mut ps = Gpi::new_memory(&mut scratch, 32, 16, &colors).unwrap();
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 32, height: 16, bits: 1 }, None, &mut scans, &mut palette,
    ).unwrap());
    ps.set_ps(&mut SegmentStore::new(), Point::default(), dcpu32_gpi::device::PU_PELS).unwrap();
    ps.set_bitmap(&mut bitmap).unwrap();
    ps.set_foreground(-2).unwrap();
    for (style, row, expected) in [
        (1, 0, b"11110000111100001111000011110000"),
        (2, 1, b"11111111000000001111111100000000"),
        (3, 2, b"11111111111100000000111100000000"),
        (4, 3, b"11110000111100000000000000000000"),
        (5, 4, b"11111111111100000000111111111111"),
        (6, 5, b"11111111111100001111000011110000"),
    ] {
        ps.set_line_style(LineStyle::from_os2(style)).unwrap();
        ps.set_position(Point::new(0, row)).unwrap();
        ps.line(Point::new(31, row)).unwrap();
        for (x, &bit) in expected.iter().enumerate() {
            assert_eq!(ps.pel_at(Point::new(x as i32, row)).unwrap() == Rgb::WHITE, bit == b'1');
        }
    }
    ps.erase();
    ps.set_line_style(LineStyle::Dot).unwrap();
    ps.set_position(Point::default()).unwrap();
    ps.line(Point::new(7, 7)).unwrap();
    ps.line(Point::new(15, 15)).unwrap();
    for (step, &bit) in b"1100110110011011".iter().enumerate() {
        let step = step as i32;
        assert_eq!(ps.pel_at(Point::new(step, step)).unwrap() == Rgb::WHITE, bit == b'1');
    }
    ps.erase();
    ps.set_position(Point::default()).unwrap();
    ps.line(Point::new(8, 4)).unwrap();
    assert_eq!(ps.pel_at(Point::new(1, 0)), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(Point::new(1, 1)), Ok(Rgb::BLACK));
}

#[test]
fn memory_dc_exchanges_bitmaps_and_writes_their_packed_rows() {
    use dcpu32_gpi::bitmap::{BitmapInfo, Compression};
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut packed = [0xa5; 8];
    let mut rgb = [0; 4];
    let mut mono_table = [Rgb::BLACK; 2];
    let mut scratch = [0; 6];
    let mut dc = Gpi::new_memory(&mut scratch, 3, 2, &colors).unwrap();
    let mut mono = Some(dc.create_bitmap(BitmapInfo { width: 3, height: 2, bits: 1 },
        Some((&[0x25; 8], &colors)), &mut packed, &mut mono_table).unwrap());
    let mut full = Some(dc.create_bitmap(BitmapInfo { width: 1, height: 1, bits: 24 },
        Some((&[12, 34, 56, 78], &[])), &mut rgb, &mut []).unwrap());
    dc.set_ps(&mut dcpu32_gpi::segments::SegmentStore::new(), Point::default(), dcpu32_gpi::device::PU_PELS).unwrap();
    dc.reset_clip(Rect::new(0, 0, 3, 2)).unwrap();
    dc.set_bitmap(&mut mono).unwrap();
    assert!(mono.is_none());
    assert_eq!(dc.pel_at(Point::new(2, 0)), Ok(Rgb::WHITE));
    dc.set_foreground(-2).unwrap();
    dc.set_pel_at(Point::default()).unwrap();
    dc.set_bitmap(&mut full).unwrap();
    assert_eq!(full.as_ref().unwrap().parameters().bits, 1);
    assert!(dc.pel_at(Point::new(2, 0)).is_err());
    dc.set_bitmap(&mut mono).unwrap();
    assert_eq!((dc.width(), dc.height()), (0, 0));
    dc.erase();
    dc.set_bitmap(&mut mono).unwrap();
    dc.bit_blt(None, &[Point::default(), Point::new(1, 1)], 0xff, Compression::Ignore).unwrap();
    dc.set_bitmap(&mut mono).unwrap();
    drop(dc);
    assert_eq!(packed, [0xa5,0x25,0x25,0x25,0x25,0x25,0x25,0x25]);
    assert_eq!(rgb, [255, 255, 255, 78]);
}

#[test]
fn bitmap_selection_rejects_an_invalid_replacement_atomically() {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo};
    let mut backing = [0; 4];
    let mut too_big = [0; 4];
    let mut scratch = [0; 1];
    let mut display = [0; 1];
    let mut screen = Gpi::new(&mut display, 1, 1, &[Rgb::BLACK]).unwrap();
    let mut dc = Gpi::new_memory(&mut scratch, 1, 1, &[Rgb::BLACK]).unwrap();
    let format = BitmapInfo { width: 1, height: 1, bits: 24 };
    let mut a = Some(dc.create_bitmap(format, None, &mut backing, &mut []).unwrap());
    assert!(screen.set_bitmap(&mut a).is_err());
    dc.set_bitmap(&mut a).unwrap();
    let mut palette = [Rgb::BLACK, Rgb::WHITE];
    let mut b = Some(dc.create_bitmap(BitmapInfo { width: 2, height: 1, bits: 1 }, None, &mut too_big, &mut palette).unwrap());
    assert_eq!(dc.set_bitmap(&mut b), Err(GpiError::CAPACITY));
    assert!(b.is_some());
    let mut view = Some(Bitmap::new(format, &[], &[0; 4]).unwrap());
    assert_eq!(dc.set_bitmap(&mut view), Err(GpiError::UNSUPPORTED));
    dc.set_bitmap(&mut a).unwrap();
    assert_eq!(a.unwrap().parameters(), format);
}

#[test]
fn memory_bitmap_erases_only_clipped_pels_at_each_indexed_depth() {
    use dcpu32_gpi::bitmap::BitmapInfo;
    for bits in [1, 4, 8] {
        let mut pixels = [0; 8];
        let mut table = [Rgb::BLACK; 256];
        let mut scratch = [0; 6];
        let colors = [Rgb::BLACK, Rgb::WHITE];
        let mut dc = Gpi::new_memory(&mut scratch, 3, 2, &colors).unwrap();
        let mut initial = [Rgb::WHITE; 256];
        initial[0] = Rgb::BLACK;
        let mut handle = Some(dc.create_bitmap(BitmapInfo { width: 3, height: 2, bits },
            Some((&[255; 8], &initial)), &mut pixels, &mut table).unwrap());
        dc.set_bitmap(&mut handle).unwrap();
        dc.set_clip(Rect::new(1, 1, 2, 2)).unwrap();
        dc.erase();
        assert_eq!(dc.pel_at(Point::new(1, 1)), Ok(Rgb::BLACK));
        drop(dc); // Writes must survive even without explicitly releasing the bitmap.
        let mut expected = [255; 8];
        match bits {
            1 => expected[4] = 0xbf,
            4 => expected[4] = 0xf0,
            _ => expected[5] = 0,
        }
        assert_eq!(pixels, expected);
    }
}

#[test]
fn bitmap_scan_transfers_preserve_true_color_on_a_monochrome_memory_dc() {
    use dcpu32_gpi::bitmap::BitmapInfo;
    let format = BitmapInfo { width: 1, height: 2, bits: 24 };
    let mut packed = [0; 8];
    let mut scratch = [0; 2];
    let mut dc = Gpi::new_memory(&mut scratch, 1, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut bitmap = Some(dc.create_bitmap(format,
        Some((&[3, 5, 7, 99, 11, 13, 17, 88], &[])), &mut packed, &mut []).unwrap());
    dc.set_bitmap(&mut bitmap).unwrap();
    let mut out = [255; 8];
    assert_eq!(dc.query_bitmap_bits(0, 2, 24, &mut [], &mut out), Ok(2));
    assert_eq!(out, [3, 5, 7, 0, 11, 13, 17, 0]);
    assert_eq!(dc.set_bitmap_bits(1, 2, format, &[], &[19, 23, 29, 0]), Ok(1));
    dc.set_bitmap(&mut bitmap).unwrap();
    assert_eq!(packed, [3, 5, 7, 99, 19, 23, 29, 88]);
}

#[test]
fn indexed_scan_transfer_keeps_duplicate_palette_indices_and_ignores_padding() {
    use dcpu32_gpi::bitmap::BitmapInfo;
    let format = BitmapInfo { width: 3, height: 1, bits: 4 };
    let mut packed = [0; 4];
    let mut stored = [Rgb::BLACK; 16];
    let mut scratch = [0; 3];
    let mut dc = Gpi::new_memory(&mut scratch, 3, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut palette = [Rgb::BLACK; 16];
    palette[2] = Rgb::new(1, 9, 17);
    palette[3] = palette[2];
    let mut bitmap = Some(dc.create_bitmap(format,
        Some((&[0, 0x0d, 0xaa, 0xbb], &palette)), &mut packed, &mut stored).unwrap());
    assert_eq!(dc.set_bitmap_bits(0, 1, format, &palette, &[0; 4]), Err(GpiError::INVALID_HANDLE));
    dc.set_bitmap(&mut bitmap).unwrap();
    dc.set_bitmap_bits(0, 1, format, &palette, &[0x32, 0x3f, 0xff, 0xff]).unwrap();
    let mut returned = [Rgb::BLACK; 16];
    let mut row = [0xff; 4];
    assert_eq!(dc.query_bitmap_bits(0, 1, 4, &mut returned, &mut row), Ok(1));
    assert_eq!(returned, palette);
    assert_eq!(row, [0x32, 0x30, 0, 0]);
    let mut wide_table = [Rgb::BLACK; 256];
    dc.query_bitmap_bits(0, 1, 8, &mut wide_table, &mut row).unwrap();
    assert_eq!(&wide_table[..16], &palette);
    for &index in &row[..3] {
        assert_eq!(wide_table[usize::from(index)], palette[2]);
    }
    let mut rgb = [0; 12];
    dc.query_bitmap_bits(0, 1, 24, &mut [], &mut rgb).unwrap();
    assert_eq!(rgb, [17,9,1, 17,9,1, 17,9,1, 0,0,0]);
    drop(dc);
    assert_eq!(packed, [0x32, 0x3d, 0xaa, 0xbb]);
}

#[test]
fn deleting_a_metafile_leaves_its_copy_independent() {
    use dcpu32_gpi::metafile::{delete_metafile, Recorder};
    let mut first = [0; 128];
    let mut second = [0; 128];
    let mut recorder = Recorder::begin(&mut first).unwrap();
    recorder.move_to(Point::new(1, 2)).unwrap();
    let mut original = Some(recorder.finish().unwrap());
    let handle = original.as_ref().unwrap();
    assert_eq!(handle.end_read_request(), Err(GpiError::INVALID_PARAMETER));
    handle.start_read_request().unwrap();
    handle.start_read_request().unwrap();
    let mut copy = Some(original.as_ref().unwrap().copy_to(&mut second).unwrap());
    let first_byte = copy.as_ref().unwrap().bytes()[0];
    copy.as_mut().unwrap().set_bits(0, &[first_byte]).unwrap();
    assert_eq!(original.as_mut().unwrap().set_bits(0, &[!first_byte]), Err(GpiError::METAFILE_IN_USE));
    assert_eq!(delete_metafile(&mut original), Err(GpiError::METAFILE_IN_USE));
    original.as_ref().unwrap().end_read_request().unwrap();
    assert_eq!(delete_metafile(&mut original), Err(GpiError::METAFILE_IN_USE));
    original.as_ref().unwrap().end_read_request().unwrap();
    assert_eq!(original.as_ref().unwrap().bytes()[0], first_byte);
    delete_metafile(&mut original).unwrap();
    assert_eq!(delete_metafile(&mut original), Err(GpiError::INVALID_HANDLE));
    first.fill(0);
    let mut pixels = [0; 4];
    let mut ps = Gpi::new(&mut pixels, 2, 2, &[Rgb::BLACK]).unwrap();
    copy.as_ref().unwrap().play(&mut ps, &mut [0; 48]).unwrap();
    assert_eq!(ps.position(), Point::new(1, 2));
    delete_metafile(&mut copy).unwrap();
    assert!(copy.is_none());
}

#[test]
fn boundary_control_measures_unclipped_geometry_in_model_space() {
    use dcpu32_gpi::{segments::SegmentStore, transform::MatrixMode, DCTL_BOUNDARY, DCTL_DISPLAY};
    let store = SegmentStore::new();
    let mut surface = [0; 4];
    let mut ps = Gpi::new(&mut surface, 2, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let empty = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    assert_eq!(ps.query_boundary_data(), Ok(empty));
    ps.set_draw_control(&store, DCTL_BOUNDARY, 1).unwrap();
    ps.set_draw_control(&store, DCTL_DISPLAY, 0).unwrap();
    assert_eq!(ps.query_draw_control(DCTL_BOUNDARY), Ok(1));
    let one = 1 << 16;
    ps.set_model_transform(&[0, one, 0, -one, 0, 0, 3, 4], MatrixMode::Replace).unwrap();
    ps.set_viewing_transform(&[one, 0, 0, 0, one, 0, 100, 100], MatrixMode::Replace).unwrap();
    ps.set_position(Point::new(2, 5)).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(empty));
    ps.draw_box(Point::new(6, 9), BoxStyle::Frame).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(-6, 6, -2, 10)));
    ps.erase();
    ps.poly_line(&[Point::new(-4, 20), Point::new(8, 0)]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(-17, 0, 3, 12)));
    assert_eq!(ps.pixels(), &[0; 4]);
    ps.set_draw_control(&store, DCTL_BOUNDARY, 0).unwrap();
    ps.set_pel_at(Point::new(250, -90)).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(-17, 0, 3, 12)));
    ps.set_draw_control(&store, DCTL_BOUNDARY, 1).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(empty));
    ps.set_pel_at(Point::new(3, 2)).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(1, 7, 1, 7)));
    ps.reset_boundary_data().unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(empty));
}

#[test]
fn retained_draw_resets_bounds_and_excludes_dynamic_segments() {
    use dcpu32_gpi::{segments::{Element, SegmentAttr, SegmentStore}, DCTL_BOUNDARY};
    let mut store = SegmentStore::new();
    for (id, x) in [(1, 3), (2, 100)] {
        store.open(id).unwrap();
        store.record(Element::Pel(Point::new(x, 0))).unwrap();
        store.close().unwrap();
    }
    store.set_segment_attr(1, SegmentAttr::Dynamic, false).unwrap();
    store.set_segment_attr(2, SegmentAttr::Dynamic, true).unwrap();
    let mut pixels = [0; 4];
    let mut ps = Gpi::new(&mut pixels, 4, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_draw_control(&store, DCTL_BOUNDARY, 1).unwrap();
    ps.set_pel_at(Point::new(-100, 1)).unwrap();
    store.draw_chain(&mut ps).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(3, 0, 3, 0)));
}

#[test]
fn cubic_bounds_include_internal_extrema_before_view_transform_and_clip() {
    use dcpu32_gpi::{segments::SegmentStore, transform::MatrixMode, DCTL_BOUNDARY, DCTL_DISPLAY};
    let store = SegmentStore::new();
    let mut surface = [0; 4];
    let mut ps = Gpi::new(&mut surface, 2, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_draw_control(&store, DCTL_BOUNDARY, 1).unwrap();
    ps.set_draw_control(&store, DCTL_DISPLAY, 0).unwrap();
    let one = 1 << 16;
    ps.set_model_transform(&[0, one, 0, -one, 0, 0, 3, 4], MatrixMode::Replace).unwrap();
    ps.set_viewing_transform(&[0, 0, 0, 0, 0], MatrixMode::Replace).unwrap();
    ps.poly_spline(&[Point::new(0, 30), Point::new(12, -30), Point::new(12, 0)]).unwrap();
    // World y extrema are ±5 sqrt(3). Model x is 3 - world y.
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(-6, 4, 12, 16)));
    assert_eq!(ps.position(), Point::new(12, 0));
    assert_eq!(ps.pixels(), &[0; 4]);
}

#[test]
fn cubic_bounds_handle_linear_derivative_and_multiple_triples() {
    use dcpu32_gpi::{segments::SegmentStore, DCTL_BOUNDARY};
    let mut surface = [0; 1];
    let mut ps = Gpi::new(&mut surface, 1, 1, &[Rgb::BLACK]).unwrap();
    ps.set_draw_control(&SegmentStore::new(), DCTL_BOUNDARY, 1).unwrap();
    ps.poly_spline(&[
        Point::new(0, 8), Point::new(8, 8), Point::new(8, 0),
        Point::new(8, -8), Point::new(16, -8), Point::new(16, 0),
    ]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(0, -6, 16, 6)));
    ps.begin_path(1).unwrap();
    ps.poly_spline(&[Point::new(50, 20), Point::new(60, 20), Point::new(70, 0)]).unwrap();
    ps.end_path().unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(0, -6, 16, 6)));
}

#[test]
fn cubic_bounds_keep_subunit_turns_and_full_range_model_coordinates() {
    use dcpu32_gpi::{segments::SegmentStore, transform::MatrixMode, DCTL_BOUNDARY};
    let mut surface = [0; 1];
    let mut ps = Gpi::new(&mut surface, 1, 1, &[Rgb::BLACK]).unwrap();
    ps.set_viewing_transform(&[0, 0, 0, 0, 0], MatrixMode::Replace).unwrap();
    ps.set_draw_control(&SegmentStore::new(), DCTL_BOUNDARY, 1).unwrap();
    // A positive tangent at t=0 puts the maximum strictly above zero.
    ps.poly_spline(&[Point::new(0, 1), Point::new(0, i32::MIN), Point::new(0, i32::MIN)]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(0, i32::MIN, 0, 1)));
    ps.reset_boundary_data().unwrap();
    ps.set_position(Point::default()).unwrap();
    // For [0, A, -A, 0] the two extrema are ±A*sqrt(3)/6.
    let a = i32::MAX;
    ps.poly_spline(&[Point::new(0, a), Point::new(0, -a), Point::default()]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(0, -619925131, 0, 619925131)));
}

#[test]
fn full_arc_bounds_include_the_transformed_ellipse_for_all_paint_styles() {
    use dcpu32_gpi::{arc::ArcParams, segments::SegmentStore, transform::MatrixMode, DCTL_BOUNDARY, DCTL_DISPLAY};
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let store = SegmentStore::new();
    ps.set_draw_control(&store, DCTL_BOUNDARY, 1).unwrap();
    ps.set_draw_control(&store, DCTL_DISPLAY, 0).unwrap();
    let one = 1 << 16;
    ps.set_model_transform(&[one, one/2, 0, -one/2, one, 0, 7, -2], MatrixMode::Replace).unwrap();
    ps.set_viewing_transform(&[one/4, 0, 0, 0, one/4, 0, 50, 50], MatrixMode::Replace).unwrap();
    ps.set_arc_params(ArcParams { p: 3, r: 4, s: -4, q: 3 }).unwrap();
    let center = Point::new(1, 3);
    ps.set_position(center).unwrap();
    for style in [BoxStyle::Fill, BoxStyle::Frame, BoxStyle::FrameFill] {
        ps.reset_boundary_data().unwrap();
        ps.full_arc(style, one + one/2).unwrap();
        assert_eq!(ps.query_boundary_data(), Ok(Rect::new(-2, -7, 15, 10)));
        assert_eq!(ps.position(), center);
    }
    assert_eq!(ps.pixels(), &[0; 9]);
}

#[test]
fn full_arc_degenerate_bounds_and_overflow_leave_ps_consistent() {
    use dcpu32_gpi::{arc::ArcParams, segments::SegmentStore, transform::MatrixMode, DCTL_BOUNDARY};
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK]).unwrap();
    ps.set_draw_control(&SegmentStore::new(), DCTL_BOUNDARY, 1).unwrap();
    let center = Point::new(1, 1);
    ps.set_position(center).unwrap();
    ps.set_arc_params(ArcParams { p: 3, r: 4, q: 8, s: 6 }).unwrap();
    ps.full_arc(BoxStyle::Frame, 1 << 16).unwrap();
    let bounds = Rect::new(-4, -9, 6, 11);
    assert_eq!(ps.query_boundary_data(), Ok(bounds));
    ps.set_arc_params(ArcParams { p: 0, r: i32::MIN, q: 0, s: 0 }).unwrap();
    ps.set_model_transform(&[i32::MAX], MatrixMode::Replace).unwrap();
    assert_eq!(ps.full_arc(BoxStyle::Frame, 255 << 16), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(ps.query_boundary_data(), Ok(bounds));
    assert_eq!(ps.position(), center);
    assert_eq!(ps.query_draw_control(DCTL_BOUNDARY), Ok(1));
}

#[test]
fn partial_arc_bounds_include_the_implicit_line_and_only_swept_extrema() {
    use dcpu32_gpi::{arc::ArcParams, segments::SegmentStore, transform::MatrixMode, DCTL_BOUNDARY, DCTL_DISPLAY};
    let segments = SegmentStore::new();
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK]).unwrap();
    let one = 1 << 16;
    ps.set_arc_params(ArcParams { p: 10, q: 10, r: 0, s: 0 }).unwrap();
    ps.set_draw_control(&segments, DCTL_BOUNDARY, 1).unwrap();
    ps.set_draw_control(&segments, DCTL_DISPLAY, 0).unwrap();
    ps.set_model_transform(&[one, 0, 0, one, one], MatrixMode::Replace).unwrap();
    ps.set_viewing_transform(&[0, 0, 0, 0, 0], MatrixMode::Replace).unwrap();
    ps.set_position(Point::new(-8, -3)).unwrap();
    ps.partial_arc(Point::new(0, 0), one, 0, 90 * one).unwrap();
    // The projected x coordinate attains 10√2 at 45 degrees.
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(-11, -3, 15, 10)));
    assert_eq!(ps.position(), Point::new(0, 10));

    ps.reset_boundary_data().unwrap();
    ps.set_position(Point::new(0, -10)).unwrap();
    ps.partial_arc(Point::new(0, 0), one, 270 * one, 90 * one).unwrap();
    // The sweep reaches 360 degrees, outside both x extrema at 45 and 225.
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(-10, -10, 10, 0)));
    assert_eq!(ps.position(), Point::new(10, 0));
    assert_eq!(ps.pixels(), &[0; 9]);
}

#[test]
fn path_fill_and_area_publish_model_bounds_only_when_rendered() {
    use dcpu32_gpi::{path::FillMode, segments::SegmentStore, transform::MatrixMode, DCTL_BOUNDARY, DCTL_DISPLAY};
    let segments = SegmentStore::new();
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK]).unwrap();
    let empty = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    ps.set_draw_control(&segments, DCTL_DISPLAY, 0).unwrap();
    ps.set_viewing_transform(&[0, 0, 0, 0, 0], MatrixMode::Replace).unwrap();

    ps.begin_path(1).unwrap();
    ps.poly_spline(&[Point::new(0, 30), Point::new(12, -30), Point::new(12, 0)]).unwrap();
    ps.set_position(Point::new(100, 100)).unwrap();
    ps.line(Point::new(150, 100)).unwrap();
    ps.end_path().unwrap();
    ps.set_draw_control(&segments, DCTL_BOUNDARY, 1).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(empty));
    ps.fill_path(1, FillMode::Alternate).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(0, -9, 150, 100)));

    ps.reset_boundary_data().unwrap();
    ps.begin_area(FillMode::Winding, false).unwrap();
    ps.set_position(Point::new(3, 2)).unwrap();
    ps.draw_box(Point::new(8, 6), BoxStyle::Frame).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(empty));
    ps.end_area().unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(3, 2, 8, 6)));

    ps.reset_boundary_data().unwrap();
    ps.begin_path(1).unwrap();
    ps.set_position(Point::new(8, 8)).unwrap();
    ps.line(Point::new(20, 8)).unwrap();
    ps.end_path().unwrap();
    ps.fill_path(1, FillMode::Winding).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(8, 8, 20, 8)));

    ps.reset_boundary_data().unwrap();
    ps.begin_area(FillMode::Winding, true).unwrap();
    ps.set_position(Point::new(4, 7)).unwrap();
    ps.line(Point::new(9, 7)).unwrap();
    ps.end_area().unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(4, 7, 9, 7)));
    assert_eq!(ps.pixels(), &[0; 9]);
}

#[test]
fn fill_path_and_area_measure_geometry_that_has_no_interior() {
    use dcpu32_gpi::{path::FillMode, segments::SegmentStore, DCTL_BOUNDARY};

    let segments = SegmentStore::new();
    let mut surface = [0; 32 * 32];
    let mut ps = Gpi::new(&mut surface, 32, 32, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_draw_control(&segments, DCTL_BOUNDARY, 1).unwrap();
    ps.set_foreground(-2).unwrap();

    for mode in [FillMode::Alternate, FillMode::Winding] {
        for area in [false, true] {
            let empty = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
            let corner = Point::new(8, 8);
            let top_right = Point::new(20, 20);
            let point = [corner];
            let rectangle = [Point::new(20, 8), top_right, Point::new(8, 20), corner];
            let reversed = [Point::new(8, 20), top_right, Point::new(20, 8), corner];
            let second = if mode == FillMode::Alternate { &rectangle } else { &reversed };

            for (figures, bounds) in [
                (&[&[][..]][..], empty),
                (&[&point[..]][..], Rect::new(8, 8, 8, 8)),
                (&[&rectangle[..], &second[..]][..], Rect::new(8, 8, 20, 20)),
            ] {
                ps.reset_boundary_data().unwrap();
                if area {
                    ps.begin_area(mode, false).unwrap();
                } else {
                    ps.begin_path(1).unwrap();
                }
                for figure in figures {
                    ps.set_position(corner).unwrap();
                    for &end in *figure {
                        ps.line(end).unwrap();
                    }
                }
                assert_eq!(ps.query_boundary_data(), Ok(empty));
                if area {
                    ps.end_area().unwrap();
                } else {
                    ps.end_path().unwrap();
                    ps.fill_path(1, mode).unwrap();
                }
                assert_eq!(ps.query_boundary_data(), Ok(bounds));
                assert_eq!(ps.pel_at(Point::new(10, 10)), Ok(Rgb::BLACK));
            }
        }
    }
}

#[test]
fn segment_window_limits_part_size_but_keeps_wide_stream_offsets() {
    use dcpu32_gpi::segments::SegmentWindow;

    let bytes = [0; 65536];
    assert!(matches!(SegmentWindow::open(&[&bytes], 0, 0), Err(GpiError::CAPACITY)));
    let parts: [&[u8]; 3] = [&bytes[..65535], &bytes[..2], &bytes[..1]];
    let mut window = SegmentWindow::open(&parts, 0, 0).unwrap();
    assert!(window.next_part());
    assert!(window.next_part());
    assert_eq!(window.offset(), 65537);
    assert_eq!(window.remaining(), 1);
    assert!(window.is_last());
}

#[test]
fn closing_and_reopening_a_device_discards_its_driver_word() {
    use dcpu32_gpi::device::{DeviceOpen, DriverInfoTarget, NativeDc, NativeDevice, OD_MEMORY};

    let mut first_pixels = [0];
    let mut second_pixels = [0];
    let dc = NativeDc::default();
    let target = DriverInfoTarget::Device(&dc);
    let mut slot = None;
    let mut device = NativeDevice::unopened(&dc, &mut slot).unwrap();
    let mut request = DeviceOpen {
        pixels: Some(&mut first_pixels), size: Point::new(1, 1),
        colors: &[Rgb::BLACK, Rgb::WHITE],
    };
    device.open(OD_MEMORY, &mut request).unwrap();
    assert_eq!(dc.driver_info(&target, Some(u32::MAX)), Some(0));
    assert_eq!(dc.driver_info(&target, None), Some(u32::MAX));
    device.close().unwrap();
    assert_eq!(dc.driver_info(&target, None), None);
    request.pixels = Some(&mut second_pixels);
    device.open(OD_MEMORY, &mut request).unwrap();
    assert_eq!(dc.driver_info(&target, None), Some(0));
}

#[test]
fn presentation_request_checks_drawing_mode_segments_and_elements() {
    use dcpu32_gpi::segments::{DrawMode, Element, ElementStorage, SegmentAttr, SegmentStore};

    let mut pixels = [0];
    let mut element = [Element::Label(0)];
    let mut ps = Gpi::new(&mut pixels, 1, 1, &[Rgb::BLACK]).unwrap();
    let mut segments = SegmentStore::new();
    assert_eq!(ps.start_request(&segments, 0x20000).err(), Some(GpiError(0x20cb)));
    assert_eq!(ps.start_request(&segments, 0x40040).err(), Some(GpiError(0x20c7)));
    assert!(ps.start_request(&segments, 0x12020).is_ok());

    segments.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    segments.set_initial_segment_attr(SegmentAttr::Visible, true);
    segments.open(1).unwrap();
    assert!(ps.start_request(&segments, 0x0240).is_ok());
    assert_eq!(ps.start_request(&segments, 0x4000).err(), Some(GpiError(0x207c)));
    assert_eq!(ps.start_request(&segments, 0x0020).err(), Some(GpiError(0x207d)));
    segments.set_segment_attr(1, SegmentAttr::Visible, false).unwrap();
    assert_eq!(ps.start_request(&segments, 0x0200).err(), Some(GpiError(0x20cf)));
    assert_eq!(ps.start_request(&segments, 0x2000).err(), Some(GpiError(0x207c)));

    segments.begin_element(1, b"", &mut ElementStorage { elements: Some(&mut element) }).unwrap();
    assert_eq!(ps.start_request(&segments, 0x00a0).err(), Some(GpiError(0x2079)));
    assert!(ps.start_request(&segments, 0x0100).is_ok());
    segments.end_element().unwrap();
    assert_eq!(ps.start_request(&segments, 0x0100).err(), Some(GpiError(0x2079)));
    assert!(ps.start_request(&segments, 0).is_ok());
}

#[test]
fn pm_rectangle_raster_preserves_attributes_and_complements_device_indices() {
    use dcpu32_gpi::{bitmap::BitmapInfo, transform::MatrixMode};

    let palette = [
        Rgb::BLACK, Rgb::new(0, 0, 255), Rgb::new(255, 0, 0), Rgb::new(255, 0, 255),
        Rgb::new(0, 255, 0), Rgb::new(0, 255, 255), Rgb::new(255, 255, 0), Rgb::WHITE,
        Rgb::new(128, 128, 128), Rgb::new(0, 0, 128), Rgb::new(128, 0, 0), Rgb::new(128, 0, 128),
        Rgb::new(0, 128, 0), Rgb::new(0, 128, 128), Rgb::new(128, 64, 0), Rgb::new(192, 192, 192),
    ];
    let mut surface = [0; 8];
    let mut backing = [0; 8];
    let mut entries = [Rgb::BLACK; 16];
    let mut ps = Gpi::new_memory(&mut surface, 4, 2, &palette).unwrap();
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 4, height: 2, bits: 4 }, Some((&[0; 8], &palette)), &mut backing, &mut entries,
    ).unwrap());
    ps.set_bitmap(&mut bitmap).unwrap();
    let position = Point::new(27, 11);
    ps.set_position(position).unwrap();
    ps.set_foreground(3).unwrap();
    ps.set_mix(MixMode::Leave).unwrap();
    ps.set_model_transform(&[65536, 0, 0, 0, 65536, 0, 20, 0, 1], MatrixMode::Replace).unwrap();
    ps.set_clip(Rect::new(1, 0, 3, 2)).unwrap();

    let rect = Rect::new(0, 0, 2, 1);
    ps.fill_device_rectangle(rect, 2).unwrap();
    assert!(ps.fill_device_rectangle(rect, 256).is_err());
    let mut rows = [0; 8];
    let mut colors = [Rgb::BLACK; 16];
    assert_eq!(ps.query_bitmap_bits(0, 2, 4, &mut colors, &mut rows), Ok(2));
    assert_eq!(rows, [2, 0, 0, 0, 0, 0, 0, 0]);

    ps.invert_device_rectangle(rect);
    assert_eq!(ps.query_bitmap_bits(0, 2, 4, &mut colors, &mut rows), Ok(2));
    assert_eq!(rows, [13, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!((ps.foreground(), ps.mix(), ps.position(), ps.save_depth()), (3, MixMode::Leave, position, 0));
}

#[cfg(feature = "pm-paint")]
#[test]
fn window_dc_associates_a_live_raster_and_batches_contiguous_writes() {
    use dcpu32_gpi::device::{NativeDc, NativeDevice, GPIA_ASSOC, GPIF_LONG, PU_PELS};
    use dcpu32_gpi::region::{Region, RegionKind};
    use dcpu32_gpi::window_raster::WindowRaster;
    use dcpu32_gpi::GpiResult;
    use std::{cell::Cell, rc::Rc};

    struct Raster {
        size: Cell<Point>,
        clipped: Cell<bool>,
        removed: Cell<bool>,
        writes: Cell<usize>,
        pels: Cell<[u8; 100]>,
    }

    impl WindowRaster for Raster {
        fn geometry(&self, clip: &mut Region) -> GpiResult<dcpu32_gpi::window_raster::WindowGeometry> {
            if self.removed.get() { return Err(GpiError::INVALID_HANDLE); }
            let size = self.size.get();
            let rect = Rect::new(i32::from(self.clipped.get()) * 2, 0, size.x, size.y);
            clip.load_disjoint_rects(core::iter::once(rect)).map_err(|_| GpiError::INVALID_SURFACE)?;
            Ok(dcpu32_gpi::window_raster::WindowGeometry {
                size, handle: core::num::NonZeroU32::new(33),
            })
        }

        fn read_span(&self, start: Point, pels: &mut [u8]) -> GpiResult<()> {
            let at = (start.y * 10 + start.x) as usize;
            pels.copy_from_slice(&self.pels.get()[at..at + pels.len()]);
            Ok(())
        }

        fn write_span(&self, start: Point, pels: &[u8]) -> GpiResult<()> {
            if self.removed.get() { return Err(GpiError::INVALID_HANDLE); }
            let at = (start.y * 10 + start.x) as usize;
            let mut plane = self.pels.get();
            plane[at..at + pels.len()].copy_from_slice(pels);
            self.pels.set(plane);
            self.writes.set(self.writes.get() + 1);
            Ok(())
        }
    }

    let raster = Rc::new(Raster {
        size: Cell::new(Point::new(4, 3)),
        clipped: Cell::new(false),
        removed: Cell::new(false),
        writes: Cell::new(0),
        pels: Cell::new([0; 100]),
    });
    let dc = NativeDc::default();
    assert_eq!(dc.open_window(23, raster.clone()), Ok(()));
    assert_eq!(dc.window_handle(), Some(23));
    assert_eq!(dc.handle().addr(), 33);
    assert_eq!(dc.open_window(24, raster.clone()), Err(GpiError::INVALID_HANDLE));
    let mut slot = None;
    let mut device = NativeDevice::unopened(&dc, &mut slot).unwrap();
    assert_eq!(device.close(), Err(GpiError::INVALID_HANDLE));
    let ps = device.create(Point::new(2, 2), PU_PELS | GPIF_LONG | GPIA_ASSOC).unwrap();
    assert_eq!(ps.native_device_handle(), dc.handle());
    assert_eq!(ps.query_clip_box(), Ok((RegionKind::Simple, Rect::new(0, 0, 4, 3))));
    ps.fill_device_rectangle(Rect::new(1, 0, 4, 2), -2).unwrap();
    assert_eq!(raster.writes.get(), 2);
    assert_eq!(ps.pel_at(Point::new(3, 1)), Ok(Rgb::WHITE));

    raster.size.set(Point::new(6, 5));
    raster.clipped.set(true);
    assert_eq!(ps.query_clip_box(), Ok((RegionKind::Simple, Rect::new(2, 0, 6, 5))));
    assert_eq!(ps.point_visible(Point::new(1, 1)), Ok(false));
    assert_eq!(ps.point_visible(Point::new(5, 4)), Ok(true));
    ps.set_foreground(-2).unwrap();
    ps.set_pel_at(Point::new(5, 4)).unwrap();
    assert_eq!(ps.pel_at(Point::new(5, 4)), Ok(Rgb::WHITE));
    assert_eq!(ps.set_pel_at(Point::new(0, 4)), Ok(()));
    assert_eq!(raster.pels.get()[40], 0);
    assert_eq!(raster.writes.get(), 3);

    raster.removed.set(true);
    assert_eq!(dc.window_handle(), None);
    assert!(!dc.is_open());
    assert_eq!(ps.query_clip_box(), Err(GpiError::INVALID_HANDLE));
    assert_eq!(ps.set_pel_at(Point::new(5, 4)), Err(GpiError::INVALID_HANDLE));
    assert_eq!(device.destroy(None), Ok(()));
    assert!(matches!(device.create(Point::default(), PU_PELS | GPIF_LONG | GPIA_ASSOC),
        Err(GpiError::INVALID_HANDLE)));
}

#[cfg(feature = "pm-paint")]
#[test]
fn cached_window_ps_draws_and_blits_signed_device_pels() {
    use dcpu32_gpi::{
        bitmap::Compression, device::{CachedWindowPs, PU_PELS}, region::{Region, RegionKind},
        window_raster::{WindowGeometry, WindowRaster}, GpiResult,
    };
    use std::{cell::RefCell, rc::Rc};

    struct Raster(RefCell<[[u8; 8]; 8]>);

    impl WindowRaster for Raster {
        fn geometry(&self, clip: &mut Region) -> GpiResult<WindowGeometry> {
            clip.load_disjoint_rects(core::iter::once(Rect::new(-2, -3, 6, 5)))
                .map_err(|_| GpiError::INVALID_SURFACE)?;
            Ok(WindowGeometry { size: Point::new(4, 4), handle: core::num::NonZeroU32::new(33) })
        }

        fn read_span(&self, start: Point, pels: &mut [u8]) -> GpiResult<()> {
            let x = (start.x + 2) as usize;
            let row = &self.0.borrow()[(start.y + 3) as usize];
            pels.copy_from_slice(&row[x..x + pels.len()]);
            Ok(())
        }

        fn write_span(&self, start: Point, pels: &[u8]) -> GpiResult<()> {
            let x = (start.x + 2) as usize;
            let row = &mut self.0.borrow_mut()[(start.y + 3) as usize];
            row[x..x + pels.len()].copy_from_slice(pels);
            Ok(())
        }
    }

    let raster = Rc::new(Raster(RefCell::new([[0; 8]; 8])));
    let display = Point::new(720, 348);
    let mut slot = CachedWindowPs::default();
    let cache = slot.open(display, raster).unwrap();
    let handle = core::ptr::from_mut(&mut *cache).cast();
    let mut size = Point::default();
    assert_eq!(cache.query_ps(&mut size), Ok(PU_PELS));
    assert_eq!(size, display);
    assert!(cache.is_micro());
    assert_eq!(cache.native_device_handle().addr(), 33);
    assert_eq!(cache.query_clip_box(), Ok((RegionKind::Simple, Rect::new(-2, -3, 6, 5))));

    let sample = Point::new(-2, -3);
    cache.fill_device_rectangle(Rect::new(-2, -3, -1, -2), -2).unwrap();
    assert_eq!(cache.pel_at(sample), Ok(Rgb::WHITE));
    assert_eq!(cache.point_visible(Point::new(-3, -3)), Ok(false));
    let points = [Point::new(-1, -2), Point::new(0, -1), sample];
    cache.bit_blt_within(&points, 0xcc, Compression::Ignore, &mut [0; 64]).unwrap();
    assert_eq!(cache.pel_at(points[0]), Ok(Rgb::WHITE));

    let mut pixels = [0; 4];
    let mut other = Gpi::new(&mut pixels, 2, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    other.set_foreground(-2).unwrap();
    other.set_background(-1).unwrap();
    other.bit_blt(Some(cache), &[Point::default(), Point::new(1, 1), sample], 0xcc, Compression::Ignore).unwrap();
    assert_eq!(other.pel_at(Point::default()), Ok(Rgb::WHITE));
    assert!(!slot.release(core::ptr::null()));
    assert!(slot.release(handle));
    assert!(!slot.release(handle));
}
