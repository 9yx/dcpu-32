use crate::*;

#[test]
fn wide_ellipse_and_rounded_rectangle_color_the_outer_band_only_once() {
    let mut pixels = [0; 22 * 22];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(22, 22, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let blue = ColorRef::rgb(0, 0, 255);
    let brush = gdi.create_solid_brush(blue).unwrap();
    let pen = gdi
        .create_styled_pen(PenStyle::Dash, 4, ColorRef::WHITE)
        .unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.select_brush(dc, brush).unwrap();
    gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
    gdi.move_to(dc, Point::new(20, 20)).unwrap();
    let bounds = Rect::new(6, 5, 16, 15);
    for rounded in [false, true] {
        gdi.set_bitmap_pixels(bitmap, &[0; 22 * 22]).unwrap();
        if rounded {
            gdi.round_rect(dc, bounds, Point::new(4, 4)).unwrap();
        } else {
            gdi.ellipse(dc, bounds).unwrap();
        }
        assert_eq!(gdi.get_pixel(dc, Point::new(10, 3)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(4, 9)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_pixel(dc, Point::new(10, 9)), Ok(blue));
        assert_eq!(gdi.get_pixel(dc, Point::new(10, 2)), Ok(ColorRef::BLACK));
        assert_eq!(gdi.current_position(dc), Ok(Point::new(20, 20)));
    }
}

#[test]
fn wide_pen_scales_logical_width_and_paints_a_single_winding_outline() {
    let mut pixels = [0; 16 * 12];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(16, 12, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
    let pen = gdi
        .create_styled_pen(PenStyle::Dash, -4, ColorRef::WHITE)
        .unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.move_to(dc, Point::new(5, 4)).unwrap();
    gdi.line_to(dc, Point::new(9, 4)).unwrap();
    for (index, &pixel) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
        let expected = (3..11).contains(&(index % 16)) && (2..6).contains(&(index / 16));
        assert_eq!(
            pixel,
            if expected { ColorRef::WHITE.raw() } else { 0 },
            "pixel {index}"
        );
    }
    gdi.set_bitmap_pixels(bitmap, &[0; 16 * 12]).unwrap();
    gdi.polyline(dc, &[Point::new(5, 4), Point::new(9, 4), Point::new(5, 4)])
        .unwrap();
    for (index, &pixel) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
        let expected = (3..11).contains(&(index % 16)) && (2..6).contains(&(index / 16));
        assert_eq!(
            pixel,
            if expected { ColorRef::WHITE.raw() } else { 0 },
            "pixel {index}"
        );
    }

    gdi.set_bitmap_pixels(bitmap, &[0; 16 * 12]).unwrap();
    let pen = gdi
        .create_styled_pen(PenStyle::Solid, 2, ColorRef::WHITE)
        .unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.set_map_mode(dc, MapMode::Anisotropic).unwrap();
    gdi.set_viewport_extent(dc, Point::new(-2, 1)).unwrap();
    gdi.set_viewport_origin(dc, Point::new(16, 0)).unwrap();
    gdi.intersect_clip_rect(dc, Rect::new(3, 3, 5, 6)).unwrap();
    gdi.move_to(dc, Point::new(3, 4)).unwrap();
    gdi.line_to(dc, Point::new(5, 4)).unwrap();
    for (index, &pixel) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
        let expected = (6..10).contains(&(index % 16)) && (3..6).contains(&(index / 16));
        assert_eq!(
            pixel,
            if expected { ColorRef::WHITE.raw() } else { 0 },
            "pixel {index}"
        );
    }
}

#[test]
fn wide_rectangle_and_polygon_share_their_closed_outline() {
    let mut pixels = [0; 16 * 12];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(16, 12, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.select_brush(dc, BrushHandle::NULL).unwrap();
    let pen = gdi
        .create_styled_pen(PenStyle::Solid, 4, ColorRef::WHITE)
        .unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.rectangle(dc, Rect::new(4, 3, 13, 10)).unwrap();
    let expected: [u32; 16 * 12] = gdi.bitmap_pixels(bitmap).unwrap().try_into().unwrap();
    assert_eq!(expected[8 + 16], ColorRef::WHITE.raw());
    assert_eq!(expected[8 + 16 * 6], 0);
    gdi.set_bitmap_pixels(bitmap, &[0; 16 * 12]).unwrap();
    gdi.polygon(
        dc,
        &[
            Point::new(4, 3),
            Point::new(12, 3),
            Point::new(12, 9),
            Point::new(4, 9),
        ],
        &mut [Point::default(); 4],
    )
    .unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), expected);
}

#[test]
fn wide_pen_uses_the_round_nib_for_large_physical_widths() {
    let mut pixels = [0; 16 * 12];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(16, 12, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let pen = gdi
        .create_styled_pen(PenStyle::Solid, 8, ColorRef::WHITE)
        .unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.move_to(dc, Point::new(5, 5)).unwrap();
    gdi.line_to(dc, Point::new(10, 5)).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 5)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 2)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 1)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(10, 5)), Ok(ColorRef::WHITE));
}

#[test]
fn hercules_pen_masks_keep_phase_after_clipping_and_mix_the_gap_color() {
    let clear = ColorRef::rgb(0x12, 0x34, 0x56);
    let ink = ColorRef::rgb(0x21, 0x43, 0x65);
    let background = ColorRef::rgb(0x76, 0x54, 0x32);
    let mut storage = [clear.raw(); 10 * 7];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(10, 7, &mut storage).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.set_background_mode(dc, BackgroundMode::Transparent)
        .unwrap();
    for (y, (style, mask)) in [
        (PenStyle::Solid, 0xffu8),
        (PenStyle::Dash, 0xe7),
        (PenStyle::Dot, 0xaa),
        (PenStyle::DashDot, 0xe4),
        (PenStyle::DashDotDot, 0xea),
        (PenStyle::Null, 0),
    ]
    .into_iter()
    .enumerate()
    {
        let pen = gdi.create_styled_pen(style, 0, ink).unwrap();
        gdi.select_pen(dc, pen).unwrap();
        gdi.move_to(dc, Point::new(-3, y as i32)).unwrap();
        gdi.line_to(dc, Point::new(10, y as i32)).unwrap();
        let row = &gdi.bitmap_pixels(bitmap).unwrap()[y * 10..y * 10 + 10];
        let expected: [u32; 10] = core::array::from_fn(|x| {
            if mask & (0x80 >> ((x + 3) & 7)) != 0 {
                ink.raw()
            } else {
                clear.raw()
            }
        });
        assert_eq!(row, expected);
    }

    gdi.set_background_color(dc, background).unwrap();
    gdi.set_background_mode(dc, BackgroundMode::Opaque).unwrap();
    gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
    let pen = gdi.create_styled_pen(PenStyle::Dot, 1, ink).unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.move_to(dc, Point::new(9, 6)).unwrap();
    gdi.line_to(dc, Point::new(0, 6)).unwrap();
    let row = &gdi.bitmap_pixels(bitmap).unwrap()[60..];
    let mark = ink.raw() ^ clear.raw();
    let gap = background.raw() ^ clear.raw();
    assert_eq!(
        row,
        [
            clear.raw(),
            mark,
            gap,
            mark,
            gap,
            mark,
            gap,
            mark,
            gap,
            mark
        ]
    );
}

#[test]
fn dashed_phase_continues_across_segments_and_closed_straight_contours() {
    let mut storage = [0; 4 * 3];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(4, 3, &mut storage).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.select_brush(dc, BrushHandle::NULL).unwrap();
    gdi.set_background_mode(dc, BackgroundMode::Transparent)
        .unwrap();
    let pen = gdi
        .create_styled_pen(PenStyle::Dot, 0, ColorRef::WHITE)
        .unwrap();
    gdi.select_pen(dc, pen).unwrap();
    let [a, b, c, d] = [
        Point::new(0, 0),
        Point::new(3, 0),
        Point::new(3, 2),
        Point::new(0, 2),
    ];
    let white = ColorRef::WHITE.raw();
    gdi.polyline(dc, &[a, b, c]).unwrap();
    assert_eq!(
        gdi.bitmap_pixels(bitmap).unwrap(),
        [white, 0, white, 0, 0, 0, 0, white, 0, 0, 0, 0]
    );
    let closed = [white, 0, white, 0, 0, 0, 0, white, white, 0, white, 0];
    gdi.set_bitmap_pixels(bitmap, &[0; 12]).unwrap();
    gdi.rectangle(dc, Rect::new(0, 0, 4, 3)).unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), closed);
    gdi.set_bitmap_pixels(bitmap, &[0; 12]).unwrap();
    gdi.polygon(dc, &[a, b, c, d], &mut [Point::default(); 4])
        .unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), closed);
}

const fn color(value: u32) -> ColorRef {
    ColorRef::from_raw(value)
}

#[test]
fn rop_tables_cover_every_input_and_keep_rgb_channel_bits() {
    for code in 1..=16 {
        let op = Rop2::new(code).unwrap();
        for pen in 0..2 {
            for dst in 0..2 {
                let answer = ((code - 1) >> (pen * 2 + dst)) & 1;
                assert_eq!(op.apply(color(pen), color(dst)).raw() & 1, answer);
            }
        }
    }
    assert_eq!(Rop2::new(0), Err(Error::InvalidParameter));
    assert_eq!(Rop2::new(17), Err(Error::InvalidParameter));
    for index in 0..=255 {
        let op = Rop3::from_index(index);
        for pattern in 0..2 {
            for src in 0..2 {
                for dst in 0..2 {
                    let answer = (u32::from(index) >> (pattern * 4 + src * 2 + dst)) & 1;
                    assert_eq!(
                        op.apply(color(pattern), color(src), color(dst)).raw() & 1,
                        answer
                    );
                }
            }
        }
    }
    let red = ColorRef::rgb(170, 0, 0);
    let cyan = ColorRef::rgb(0, 109, 227);
    assert_eq!(Rop3::SRCCOPY.apply(ColorRef::WHITE, red, cyan), red);
    assert_eq!(
        Rop3::SRCINVERT.apply(ColorRef::WHITE, red, cyan),
        ColorRef::rgb(170, 109, 227)
    );
    assert_eq!(
        Rop3::DSTINVERT.apply(red, cyan, ColorRef::BLACK),
        ColorRef::WHITE
    );
    assert_eq!(Rop3::PATCOPY.apply(cyan, red, ColorRef::BLACK), cyan);
    assert!(!Rop3::PATCOPY.uses_source());
}

#[test]
fn logical_coordinates_are_signed_wide_and_clipped_in_device_space() {
    let mut pixels = [0; 32];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(8, 4, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let mapping = Mapping::new(
        Point::new(70_000, -90_000),
        Point::new(2, 2),
        Point::new(2, 3),
        Point::new(4, -2),
    )
    .unwrap();
    gdi.set_mapping(dc, mapping).unwrap();
    assert_eq!(
        mapping.logical_to_device(Point::new(70_002, -89_999)),
        Ok(Point::new(6, 2))
    );
    assert_eq!(
        mapping.device_to_logical(Point::new(6, 2)),
        Ok(Point::new(70_002, -89_999))
    );
    gdi.select_pen(dc, PenHandle::WHITE).unwrap();
    assert_eq!(
        gdi.exclude_clip_rect(dc, Rect::new(70_001, -90_000, 70_002, -89_998)),
        Ok(RegionKind::Complex)
    );
    gdi.move_to(dc, Point::new(69_999, -89_999)).unwrap();
    gdi.line_to(dc, Point::new(70_003, -89_999)).unwrap();
    let row = &gdi.bitmap_pixels(bitmap).unwrap()[16..24];
    assert_eq!(
        row,
        &[0xffffff, 0xffffff, 0xffffff, 0xffffff, 0, 0, 0xffffff, 0xffffff]
    );
    assert_eq!(gdi.current_position(dc), Ok(Point::new(70_003, -89_999)));
    gdi.set_mapping(dc, Mapping::TEXT).unwrap();
    gdi.select_clip_rgn(dc, None).unwrap();
    gdi.move_to(dc, Point::new(i32::MIN, 0)).unwrap();
    gdi.line_to(dc, Point::new(i32::MAX, 0)).unwrap();
    assert_eq!(&gdi.bitmap_pixels(bitmap).unwrap()[..8], &[0xffffff; 8]);
    assert_eq!(mul_div(100_000, 100_000, 2_000), Ok(5_000_000));
    assert_eq!(mul_div(-1, 3, 2), Ok(-2));
    assert_eq!(mul_div(i32::MAX, i32::MAX, 1), Err(Error::Overflow));
}

#[test]
fn saved_selection_holds_references_and_deletion_does_not_recycle_id() {
    let mut pixels = [0; 4];
    let mut gdi = Gdi::new();
    let a = gdi.create_compatible_dc().unwrap();
    let b = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(2, 2, &mut pixels).unwrap();
    let brush = gdi.create_solid_brush(color(0x102040)).unwrap();
    gdi.select_bitmap(a, bitmap).unwrap();
    gdi.select_brush(a, brush).unwrap();
    assert_eq!(gdi.save_dc(a), Ok(1));
    gdi.select_default_bitmap(a).unwrap();
    gdi.select_brush(a, BrushHandle::NULL).unwrap();
    assert_eq!(gdi.select_bitmap(b, bitmap), Err(Error::InUse));
    assert_eq!(gdi.delete_object(Object::Brush(brush)), Err(Error::InUse));
    assert_eq!(gdi.delete_bitmap(bitmap), Err(Error::InUse));
    assert_eq!(gdi.restore_dc(a, i32::MIN), Err(Error::InvalidParameter));
    gdi.restore_dc(a, -1).unwrap();
    gdi.pat_blt(a, Rect::new(0, 0, 2, 2), Rop3::PATCOPY)
        .unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap), Ok([0x102040; 4].as_slice()));
    assert_eq!(gdi.restore_dc(a, 1), Err(Error::InvalidParameter));
    gdi.delete_dc(a).unwrap();
    gdi.delete_object(Object::Brush(brush)).unwrap();
    let storage = gdi.delete_bitmap(bitmap).unwrap();
    let replacement = gdi.create_bitmap(2, 2, storage).unwrap();
    assert_ne!(replacement, bitmap);
    assert_eq!(gdi.select_bitmap(b, bitmap), Err(Error::InvalidHandle));
    assert_eq!(gdi.select_bitmap(b, replacement), Ok(None));
}

#[test]
fn handles_above_sixteen_bits_and_table_exhaustion_are_checked() {
    let mut gdi = Gdi::new();
    let mut last = 0;
    for _ in 0..70_000 {
        let pen = gdi.create_pen(ColorRef::BLACK).unwrap();
        assert!(pen.raw() > last);
        last = pen.raw();
        gdi.delete_object(Object::Pen(pen)).unwrap();
    }
    assert!(last > u16::MAX as u32);
    let all = core::array::from_fn::<_, 16, _>(|_| gdi.create_pen(ColorRef::BLACK).unwrap());
    assert_eq!(gdi.create_pen(ColorRef::BLACK), Err(Error::Capacity));
    gdi.delete_object(Object::Pen(all[0])).unwrap();
    let replacement = gdi.create_pen(ColorRef::BLACK).unwrap();
    assert!(replacement.raw() > all[15].raw());
}

#[test]
fn blt_self_copies_use_original_pixels_and_snapshot_scaled_overlap() {
    let mut pixels = [1, 2, 3, 4, 5, 6];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(6, 1, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.bit_blt(
        dc,
        Rect::new(1, 0, 6, 1),
        dc,
        Point::new(0, 0),
        Rop3::SRCCOPY,
    )
    .unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap), Ok([1, 1, 2, 3, 4, 5].as_slice()));
    gdi.bit_blt(
        dc,
        Rect::new(0, 0, 5, 1),
        dc,
        Point::new(1, 0),
        Rop3::SRCCOPY,
    )
    .unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap), Ok([1, 2, 3, 4, 5, 5].as_slice()));
    assert_eq!(
        gdi.stretch_blt(
            dc,
            Rect::new(0, 0, 6, 1),
            dc,
            Rect::new(3, 0, 0, 1),
            Rop3::SRCCOPY,
            &mut [0; 2]
        ),
        Err(Error::ScratchTooSmall)
    );
    assert_eq!(gdi.bitmap_pixels(bitmap), Ok([1, 2, 3, 4, 5, 5].as_slice()));
    gdi.stretch_blt(
        dc,
        Rect::new(0, 0, 6, 1),
        dc,
        Rect::new(3, 0, 0, 1),
        Rop3::SRCCOPY,
        &mut [0; 3],
    )
    .unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap), Ok([3, 3, 2, 2, 1, 1].as_slice()));
}

#[test]
fn bitmap_contraction_applies_destination_mode_before_raster_operation() {
    let common = 0x80_0000;
    let mut source = core::array::from_fn::<_, 10, _>(|i| common | (1 << i));
    let mut destination = [7, 9];
    let mut gdi = Gdi::new();
    let sd = gdi.create_compatible_dc().unwrap();
    let dd = gdi.create_compatible_dc().unwrap();
    let sb = gdi.create_bitmap(5, 2, &mut source).unwrap();
    let db = gdi.create_bitmap(2, 1, &mut destination).unwrap();
    gdi.select_bitmap(sd, sb).unwrap();
    gdi.select_bitmap(dd, db).unwrap();
    gdi.set_stretch_blt_mode(sd, StretchBltMode::WhiteOnBlack)
        .unwrap();

    let dest = Rect::new(0, 0, 2, 1);
    let src = Rect::new(0, 0, 5, 2);
    assert_eq!(gdi.stretch_blt_mode(dd), Ok(StretchBltMode::BlackOnWhite));
    gdi.stretch_blt(dd, dest, sd, src, Rop3::SRCINVERT, &mut [])
        .unwrap();
    assert_eq!(
        gdi.bitmap_pixels(db),
        Ok([common | 7, common | 9].as_slice())
    );

    let saved = gdi.save_dc(dd).unwrap();
    assert_eq!(
        gdi.set_stretch_blt_mode(dd, StretchBltMode::WhiteOnBlack),
        Ok(StretchBltMode::BlackOnWhite)
    );
    assert_eq!(gdi.stretch_blt_mode(dd), Ok(StretchBltMode::WhiteOnBlack));
    gdi.stretch_blt(dd, dest, sd, src, Rop3::SRCCOPY, &mut [])
        .unwrap();
    assert_eq!(
        gdi.bitmap_pixels(db),
        Ok([common | 99, common | 924].as_slice())
    );

    gdi.set_stretch_blt_mode(dd, StretchBltMode::ColorOnColor)
        .unwrap();
    gdi.stretch_blt(dd, dest, sd, src, Rop3::SRCCOPY, &mut [])
        .unwrap();
    assert_eq!(
        gdi.bitmap_pixels(db),
        Ok([common | 1, common | 4].as_slice())
    );
    gdi.restore_dc(dd, saved).unwrap();
    assert_eq!(gdi.stretch_blt_mode(dd), Ok(StretchBltMode::BlackOnWhite));

    // Differing DC transformations route BitBlt through the same reduction.
    let half = Mapping::new(
        Point::new(0, 0),
        Point::new(2, 2),
        Point::new(0, 0),
        Point::new(1, 1),
    )
    .unwrap();
    gdi.set_mapping(dd, half).unwrap();
    gdi.bit_blt(
        dd,
        Rect::new(0, 0, 4, 2),
        sd,
        Point::new(0, 0),
        Rop3::SRCCOPY,
    )
    .unwrap();
    assert_eq!(gdi.bitmap_pixels(db), Ok([common; 2].as_slice()));
}

#[test]
fn contraction_preserves_mirrored_phase_and_bounds_source_work() {
    let mut source = [1, 2, 4, 8, 16];
    let mut destination = [0; 2];
    let mut gdi = Gdi::new();
    let sd = gdi.create_compatible_dc().unwrap();
    let dd = gdi.create_compatible_dc().unwrap();
    let sb = gdi.create_bitmap(5, 1, &mut source).unwrap();
    let db = gdi.create_bitmap(2, 1, &mut destination).unwrap();
    gdi.select_bitmap(sd, sb).unwrap();
    gdi.select_bitmap(dd, db).unwrap();
    gdi.set_stretch_blt_mode(dd, StretchBltMode::WhiteOnBlack)
        .unwrap();
    gdi.intersect_clip_rect(dd, Rect::new(1, 0, 2, 1)).unwrap();
    gdi.stretch_blt(
        dd,
        Rect::new(0, 0, 2, 1),
        sd,
        Rect::new(5, 0, 0, 1),
        Rop3::SRCCOPY,
        &mut [],
    )
    .unwrap();
    assert_eq!(gdi.bitmap_pixels(db), Ok([0, 7].as_slice()));
    gdi.stretch_blt(
        dd,
        Rect::new(1, 0, 2, 1),
        sd,
        Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX),
        Rop3::SRCCOPY,
        &mut [],
    )
    .unwrap();
    assert_eq!(gdi.bitmap_pixels(db), Ok([0, 31].as_slice()));
}

#[test]
fn aliased_contraction_reads_original_source_bins() {
    let mut source = [1, 2, 4, 8];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(4, 1, &mut source).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.set_stretch_blt_mode(dc, StretchBltMode::WhiteOnBlack)
        .unwrap();
    let dst = Rect::new(2, 0, 4, 1);
    let src = Rect::new(0, 0, 4, 1);
    assert_eq!(
        gdi.stretch_blt(dc, dst, dc, src, Rop3::SRCCOPY, &mut [0; 3]),
        Err(Error::ScratchTooSmall)
    );
    assert_eq!(gdi.bitmap_pixels(bitmap), Ok([1, 2, 4, 8].as_slice()));
    gdi.stretch_blt(dc, dst, dc, src, Rop3::SRCCOPY, &mut [0; 4])
        .unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap), Ok([1, 2, 3, 12].as_slice()));
}

#[test]
fn ega_stretch_reduces_color_before_matching_the_source_background() {
    // Captured from the CompuData OEM EGAHIRES.DRV in 640×350 color mode.
    const OEM: &[u8; 108] =
        include_bytes!("../tests/fixtures/win101-oem-ega-stretch-to-mono.bin");
    let mut source = [0x99, 0, 0x55, 0, 0x33, 0];
    let mut destination = [0; 2];
    let mut gdi = Gdi::new();
    let src = gdi.create_compatible_dc().unwrap();
    let dst = gdi.create_compatible_dc().unwrap();
    let ega = gdi.create_packed_bitmap(8, 1, 3, 1, &mut source).unwrap();
    let mono = gdi
        .create_packed_bitmap(16, 1, 1, 1, &mut destination)
        .unwrap();
    gdi.select_bitmap(src, ega).unwrap();
    gdi.select_bitmap(dst, mono).unwrap();
    let mut expected = OEM.chunks_exact(2);
    for (source_background, destination_background) in [
        (0xffff, 0xffffff),
        (0xff, 0xffffff),
        (0, 0xff),
        (0xff0000, 0),
        (0xff00, 0xffff),
        (0xffffff, 0),
    ] {
        gdi.set_background_color(src, ColorRef::from_raw(source_background))
            .unwrap();
        gdi.set_background_color(dst, ColorRef::from_raw(destination_background))
            .unwrap();
        for mode in [
            StretchBltMode::BlackOnWhite,
            StretchBltMode::WhiteOnBlack,
            StretchBltMode::ColorOnColor,
        ] {
            gdi.set_stretch_blt_mode(dst, mode).unwrap();
            for width in [8, 5, 12] {
                gdi.set_bitmap_bits(mono, &[0; 2]).unwrap();
                let rectangle = Rect::new(0, 0, width, 1);
                gdi.stretch_blt(
                    dst,
                    rectangle,
                    src,
                    Rect::new(0, 0, 8, 1),
                    Rop3::SRCCOPY,
                    &mut [],
                )
                .unwrap();
                let mut result = [0; 2];
                gdi.get_bitmap_bits(mono, &mut result).unwrap();
                let reference = expected.next().unwrap();
                let mask = u16::MAX << (16 - width);
                let reference = u16::from_be_bytes(reference.try_into().unwrap()) & mask;
                assert_eq!(
                    u16::from_be_bytes(result),
                    reference,
                    "background={source_background:06x}, {mode:?}, width={width}"
                );
                if width == 8 {
                    gdi.set_bitmap_bits(mono, &[0; 2]).unwrap();
                    gdi.bit_blt(dst, rectangle, src, Point::new(0, 0), Rop3::SRCCOPY)
                        .unwrap();
                    gdi.get_bitmap_bits(mono, &mut result).unwrap();
                    assert_eq!(u16::from_be_bytes(result), reference);
                }
            }
        }
    }
    assert!(expected.next().is_none());
}

#[test]
fn ega_stretch_reduces_monochrome_bits_before_expanding_dc_colors() {
    const OEM: &[u8; 54] =
        include_bytes!("../tests/fixtures/win101-oem-mono-stretch-to-ega.bin");
    let mut source = [0x99, 0];
    let mut destination = [0; 6];
    let mut gdi = Gdi::new();
    let src = gdi.create_compatible_dc().unwrap();
    let dst = gdi.create_compatible_dc().unwrap();
    let mono = gdi.create_packed_bitmap(8, 1, 1, 1, &mut source).unwrap();
    let ega = gdi
        .create_packed_bitmap(16, 1, 3, 1, &mut destination)
        .unwrap();
    gdi.select_bitmap(src, mono).unwrap();
    gdi.select_bitmap(dst, ega).unwrap();
    gdi.set_background_color(dst, ColorRef::rgb(255, 255, 0))
        .unwrap();
    gdi.set_text_color(dst, ColorRef::rgb(0, 0, 255)).unwrap();
    let mut expected = OEM.chunks_exact(6);
    for mode in [
        StretchBltMode::BlackOnWhite,
        StretchBltMode::WhiteOnBlack,
        StretchBltMode::ColorOnColor,
    ] {
        gdi.set_stretch_blt_mode(dst, mode).unwrap();
        for width in [8, 5, 12] {
            let mut result = [0; 6];
            gdi.set_bitmap_bits(ega, &result).unwrap();
            let rect = Rect::new(0, 0, width, 1);
            gdi.stretch_blt(
                dst,
                rect,
                src,
                Rect::new(0, 0, 8, 1),
                Rop3::SRCCOPY,
                &mut [],
            )
            .unwrap();
            gdi.get_bitmap_bits(ega, &mut result).unwrap();
            let reference = expected.next().unwrap();
            let mask = (u16::MAX << (16 - width)).to_be_bytes();
            for (index, &byte) in result.iter().enumerate() {
                assert_eq!(
                    byte,
                    reference[index] & mask[index % 2],
                    "{mode:?}, width={width}, byte={index}"
                );
            }
        }
    }
    assert!(expected.next().is_none());
}

#[test]
fn hercules_stretch_phase_matches_oem_on_both_axes_and_with_clipping() {
    const OEM: &[u8; 828] = include_bytes!("../tests/fixtures/win101-oem-stretch-phase.bin");
    let cases = [
        (0, 3, 0, 7),
        (0, 4, 0, 7),
        (0, 10, 0, 7),
        (0, 9, 0, 6),
        (0, 4, 7, -7),
        (-2, 6, 0, 7),
    ];
    let mut fixtures = OEM.as_slice();
    for vertical in [false, true] {
        let mut source = core::array::from_fn::<_, 14, _>(|index| {
            if index % 2 == 0 {
                0x80 >> (index / 2)
            } else {
                0
            }
        });
        let mut destination = [0; 32];
        let mut gdi = Gdi::new();
        let sd = gdi.create_compatible_dc().unwrap();
        let dd = gdi.create_compatible_dc().unwrap();
        let sb = gdi.create_packed_bitmap(7, 7, 1, 1, &mut source).unwrap();
        let (width, height) = if vertical { (7, 16) } else { (16, 7) };
        let db = gdi
            .create_packed_bitmap(width, height, 1, 1, &mut destination)
            .unwrap();
        gdi.select_bitmap(sd, sb).unwrap();
        gdi.select_bitmap(dd, db).unwrap();
        let rect = |start, length| {
            if vertical {
                Rect::new(0, start, 7, start + length)
            } else {
                Rect::new(start, 0, start + length, 7)
            }
        };
        for mode in [
            StretchBltMode::BlackOnWhite,
            StretchBltMode::WhiteOnBlack,
            StretchBltMode::ColorOnColor,
        ] {
            gdi.set_stretch_blt_mode(dd, mode).unwrap();
            for (index, (dst, dw, src, sw)) in cases.into_iter().enumerate() {
                let mut result = [0; 32];
                let length = (height * 2) as usize;
                let (expected, rest) = fixtures.split_at(length);
                fixtures = rest;
                gdi.set_bitmap_bits(db, &result[..length]).unwrap();
                gdi.stretch_blt(dd, rect(dst, dw), sd, rect(src, sw), Rop3::SRCCOPY, &mut [])
                    .unwrap();
                gdi.get_bitmap_bits(db, &mut result[..length]).unwrap();
                if vertical && index == 4 && mode != StretchBltMode::ColorOnColor {
                    // OEM reverse vertical reduction seeds the first row from
                    // a different pair. The native path uses source rows 6 and 5.
                    let mut bounded = [0; 32];
                    bounded.copy_from_slice(expected);
                    bounded[0] = if mode == StretchBltMode::WhiteOnBlack {
                        0x06
                    } else {
                        0
                    };
                    assert_eq!(result, bounded);
                } else {
                    assert_eq!(
                        &result[..length],
                        expected,
                        "vertical={vertical}, mode={mode:?}, case={index}"
                    );
                }
            }
        }
    }
    assert!(fixtures.is_empty());
}

#[test]
fn hercules_stretch_with_negative_destination_extents_matches_oem_sampling() {
    const OEM: &[u8; 2430] =
        include_bytes!("../tests/fixtures/win101-oem-stretch-negative-destination.bin");
    let cases = [
        (8, -4, 2, 7),
        (8, -4, 8, -7),
        (14, -10, 2, 7),
        (14, -10, 8, -7),
        (13, -7, 2, 7),
        (8, -4, 2, 6),
        (8, -4, 3, 5),
        (8, -4, 8, -6),
        (8, -4, 7, -5),
        (12, -9, 2, 6),
        (12, -9, 7, -6),
        (14, -10, 2, 4),
        (14, -10, 5, -4),
        (9, -5, 2, 2),
        (9, -5, 3, -2),
    ];
    let mut fixture = OEM.as_slice();
    for vertical in [false, true] {
        let mut source = [0; 22];
        for (row, bytes) in source.chunks_exact_mut(2).enumerate() {
            bytes.copy_from_slice(&(0x8000u16 >> row).to_be_bytes());
        }
        let mut destination = [0; 32];
        let mut gdi = Gdi::new();
        let sd = gdi.create_compatible_dc().unwrap();
        let dd = gdi.create_compatible_dc().unwrap();
        let sb = gdi.create_packed_bitmap(11, 11, 1, 1, &mut source).unwrap();
        let (width, height) = if vertical { (11, 16) } else { (16, 11) };
        let db = gdi
            .create_packed_bitmap(width, height, 1, 1, &mut destination)
            .unwrap();
        gdi.select_bitmap(sd, sb).unwrap();
        gdi.select_bitmap(dd, db).unwrap();
        let rect = |start, length| {
            if vertical {
                Rect::new(0, start, 11, start + length)
            } else {
                Rect::new(start, 0, start + length, 11)
            }
        };
        for (dst, dw, src, sw) in cases {
            for mode in [
                StretchBltMode::BlackOnWhite,
                StretchBltMode::WhiteOnBlack,
                StretchBltMode::ColorOnColor,
            ] {
                let length = (height * 2) as usize;
                let (expected, rest) = fixture.split_at(length);
                fixture = rest;
                let mut result = [0; 32];
                gdi.set_bitmap_bits(db, &result[..length]).unwrap();
                let source_edge = src + i32::from(sw < 0);
                gdi.set_stretch_blt_mode(dd, mode).unwrap();
                gdi.stretch_blt(
                    dd,
                    rect(dst, dw),
                    sd,
                    rect(source_edge, sw),
                    Rop3::SRCCOPY,
                    &mut [],
                )
                .unwrap();
                gdi.get_bitmap_bits(db, &mut result[..length]).unwrap();
                let mut bounded = [0; 32];
                bounded[..length].copy_from_slice(expected);
                if mode == StretchBltMode::ColorOnColor {
                    // The OEM can reuse the edge of an earlier stretch.
                    // The native intermediate raster starts at zero.
                    let edge = (dst + dw) as usize;
                    if vertical {
                        bounded[edge * 2..edge * 2 + 2].fill(0);
                    } else {
                        for row in bounded[..length].chunks_exact_mut(2) {
                            row[edge / 8] &= !(0x80 >> (edge % 8));
                        }
                    }
                }
                assert_eq!(
                    result, bounded,
                    "vertical={vertical}, mode={mode:?}, dst={dst}/{dw}, src={src}/{sw}"
                );
            }
        }
    }
    assert!(fixture.is_empty());
}

#[test]
fn monochrome_stretch_combines_bits_before_applying_text_and_background_colors() {
    let mut source = [0x40, 0];
    let mut pixels = [0];
    let mut gdi = Gdi::new();
    let source_bitmap = gdi.create_packed_bitmap(2, 1, 1, 1, &mut source).unwrap();
    let target_bitmap = gdi.create_bitmap(1, 1, &mut pixels).unwrap();
    let source = gdi.create_compatible_dc().unwrap();
    let target = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(source, source_bitmap).unwrap();
    gdi.select_bitmap(target, target_bitmap).unwrap();
    let text = ColorRef::rgb(255, 0, 0);
    let background = ColorRef::rgb(0, 0, 255);
    gdi.set_text_color(target, text).unwrap();
    gdi.set_background_color(target, background).unwrap();
    for (mode, expected) in [
        (StretchBltMode::BlackOnWhite, text),
        (StretchBltMode::WhiteOnBlack, background),
        (StretchBltMode::ColorOnColor, background),
    ] {
        gdi.set_stretch_blt_mode(target, mode).unwrap();
        gdi.stretch_blt(
            target,
            Rect::new(0, 0, 1, 1),
            source,
            Rect::new(0, 0, 2, 1),
            Rop3::SRCCOPY,
            &mut [],
        )
        .unwrap();
        assert_eq!(gdi.get_pixel(target, Point::default()), Ok(expected));
    }
}

#[test]
fn blt_clips_destination_and_preserves_source_regardless_of_its_clip() {
    let mut source = [1, 2, 3, 4];
    let mut dest = [0; 4];
    let mut gdi = Gdi::new();
    let sd = gdi.create_compatible_dc().unwrap();
    let dd = gdi.create_compatible_dc().unwrap();
    let sb = gdi.create_bitmap(4, 1, &mut source).unwrap();
    let db = gdi.create_bitmap(4, 1, &mut dest).unwrap();
    gdi.select_bitmap(sd, sb).unwrap();
    gdi.select_bitmap(dd, db).unwrap();
    gdi.intersect_clip_rect(sd, Rect::new(9, 1, 10, 2)).unwrap();
    gdi.intersect_clip_rect(dd, Rect::new(1, 0, 4, 1)).unwrap();
    gdi.bit_blt(
        dd,
        Rect::new(0, 0, 4, 1),
        sd,
        Point::new(0, 0),
        Rop3::SRCCOPY,
    )
    .unwrap();
    assert_eq!(gdi.bitmap_pixels(db), Ok([0, 2, 3, 4].as_slice()));
    assert_eq!(
        gdi.pat_blt(dd, Rect::new(0, 0, 3, 1), Rop3::SRCCOPY),
        Err(Error::InvalidParameter)
    );
    assert_eq!(gdi.bitmap_pixels(db), Ok([0, 2, 3, 4].as_slice()));
}

#[test]
fn regions_combine_without_overlap_and_selection_copies() {
    let mut gdi = Gdi::new();
    let mut pixels = [0; 16];
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(4, 4, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let a = gdi.create_rect_rgn(Rect::new(0, 0, 4, 4)).unwrap();
    let b = gdi.create_rect_rgn(Rect::new(1, 1, 3, 3)).unwrap();
    assert_eq!(
        gdi.combine_rgn(a, a, b, CombineMode::Diff),
        Ok(RegionKind::Complex)
    );
    assert!(gdi.region(a).unwrap().contains(Point::new(0, 0)));
    assert!(!gdi.region(a).unwrap().contains(Point::new(1, 1)));
    assert_eq!(gdi.select_clip_rgn(dc, Some(a)), Ok(RegionKind::Complex));
    gdi.delete_object(Object::Region(a)).unwrap();
    gdi.pat_blt(dc, Rect::new(0, 0, 4, 4), Rop3::PATCOPY)
        .unwrap();
    assert_eq!(
        gdi.get_pixel(dc, Point::new(1, 1)),
        Err(Error::InvalidParameter)
    );
    assert_eq!(gdi.bitmap_pixels(bitmap).unwrap()[5], 0);
    assert_eq!(gdi.bitmap_pixels(bitmap).unwrap()[15], 0xffffff);
}

#[test]
fn xor_rectangle_paints_every_point_once_and_pattern_brush_repeats() {
    let mut pixels = [0; 16];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(4, 4, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.select_pen(dc, PenHandle::WHITE).unwrap();
    gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
    gdi.rectangle(dc, Rect::new(0, 0, 3, 3)).unwrap();
    assert_eq!(
        gdi.bitmap_pixels(bitmap),
        Ok([
            0xffffff, 0xffffff, 0xffffff, 0, 0xffffff, 0xffffff, 0xffffff, 0, 0xffffff,
            0xffffff, 0xffffff, 0, 0, 0, 0, 0,
        ]
        .as_slice())
    );
    gdi.rectangle(dc, Rect::new(0, 0, 3, 3)).unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap), Ok([0; 16].as_slice()));
    let hatch = gdi
        .create_hatch_brush(Hatch::Vertical, ColorRef::WHITE)
        .unwrap();
    gdi.set_brush_origin(dc, Point::new(2, 0)).unwrap();
    gdi.select_brush(dc, hatch).unwrap();
    gdi.set_background_mode(dc, BackgroundMode::Transparent)
        .unwrap();
    gdi.pat_blt(dc, Rect::new(0, 0, 4, 4), Rop3::PATCOPY)
        .unwrap();
    assert_eq!(
        gdi.bitmap_pixels(bitmap),
        Ok(
            [0, 0, 0xffffff, 0, 0, 0, 0xffffff, 0, 0, 0, 0xffffff, 0, 0, 0, 0xffffff, 0,]
                .as_slice()
        )
    );
}

#[test]
fn ellipse_round_rectangle_and_polygon_fill_keep_bounds_and_fill_mode() {
    let mut storage = [0; 36];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(6, 6, &mut storage).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let pen = gdi.create_pen(color(0x55)).unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.ellipse(dc, Rect::new(0, 0, 5, 5)).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 2)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 2)), Ok(color(0x55)));
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 2)), Ok(ColorRef::WHITE));

    gdi.set_bitmap_pixels(bitmap, &[0; 36]).unwrap();
    gdi.round_rect(dc, Rect::new(0, 0, 6, 6), Point::new(5, 5))
        .unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 0)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 2)), Ok(color(0x55)));
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 2)), Ok(ColorRef::WHITE));

    gdi.set_bitmap_pixels(bitmap, &[0; 36]).unwrap();
    gdi.select_pen(dc, PenHandle::NULL).unwrap();
    let contour = [
        Point::new(1, 1),
        Point::new(5, 1),
        Point::new(5, 5),
        Point::new(1, 5),
        Point::new(1, 1),
        Point::new(5, 1),
        Point::new(5, 5),
        Point::new(1, 5),
    ];
    let mut vertices = [Point::default(); 8];
    gdi.polygon(dc, &contour, &mut vertices).unwrap();
    assert_eq!(gdi.bitmap_pixels(bitmap), Ok([0; 36].as_slice()));
    gdi.set_poly_fill_mode(dc, FillMode::Winding).unwrap();
    gdi.polygon(dc, &contour, &mut vertices).unwrap();
    assert_eq!(gdi.get_pixel(dc, Point::new(2, 2)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 1)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(5, 4)), Ok(ColorRef::BLACK));
}

#[test]
fn flood_fill_preserves_boundary_and_is_atomic_for_insufficient_scratch() {
    let mut storage = [1, 1, 1, 1, 1, 1, 0, 0, 1, 0, 1, 0, 2, 1, 0];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(5, 3, &mut storage).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let brush = gdi.create_solid_brush(color(0x55)).unwrap();
    gdi.select_brush(dc, brush).unwrap();
    assert_eq!(
        gdi.flood_fill(dc, Point::new(1, 1), color(1), &mut [0], &mut [0; 14]),
        Err(Error::ScratchTooSmall)
    );
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 1)), Ok(ColorRef::BLACK));
    assert_eq!(
        gdi.flood_fill(dc, Point::new(1, 1), color(1), &mut [0], &mut [0; 15]),
        Ok(4)
    );
    assert_eq!(
        gdi.bitmap_pixels(bitmap),
        Ok([1, 1, 1, 1, 1, 1, 0x55, 0x55, 1, 0, 1, 0x55, 0x55, 1, 0,].as_slice())
    );
}

#[test]
fn text_out_uses_logical_origin_saved_font_and_spacing() {
    let mut fnt = [0u8; 133];
    let file_size = fnt.len() as u32;
    fnt[2..6].copy_from_slice(&file_size.to_le_bytes());
    fnt[105..109].copy_from_slice(&128u32.to_le_bytes());
    fnt[113..117].copy_from_slice(&124u32.to_le_bytes());
    for (offset, value) in [(0, 0x0100u16), (74, 2), (86, 1), (88, 2), (99, 2)] {
        fnt[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }
    fnt[95..99].copy_from_slice(&[b'A', b'B', 1, 0]);
    fnt[124..128].copy_from_slice(&[0x80, 0, 0x40, 0]);
    fnt[128..].copy_from_slice(b"Test\0");
    let font = font::RasterFont::parse(&fnt).unwrap();

    let mut storage = [0; 16];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(8, 2, &mut storage).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let handle = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, handle).unwrap();
    assert_eq!(gdi.text_face(dc), Ok(b"Test".as_slice()));
    assert_eq!(gdi.text_metrics(dc).unwrap().height, 2);
    gdi.set_text_color(dc, color(0xbbaaff)).unwrap();
    gdi.set_background_color(dc, color(0x11)).unwrap();
    gdi.set_text_character_extra(dc, 1).unwrap();
    gdi.set_text_justification(dc, 3, 2).unwrap();
    assert_eq!(gdi.text_extent(dc, b"AA"), Ok(Point::new(7, 2)));
    gdi.move_to(dc, Point::new(22, 33)).unwrap();
    gdi.text_out(dc, Point::new(1, 0), b"A").unwrap();
    assert_eq!(gdi.text_extent(dc, b"A"), Ok(Point::new(4, 2)));
    assert_eq!(gdi.current_position(dc), Ok(Point::new(22, 33)));
    assert_eq!(
        gdi.bitmap_pixels(bitmap),
        Ok([0, 0xbbaaff, 0x11, 0x11, 0, 0, 0, 0, 0, 0x11, 0x11, 0x11, 0, 0, 0, 0,].as_slice())
    );
    assert_eq!(
        gdi.text_out(dc, Point::new(i32::MAX - 1, 0), b"A"),
        Err(Error::Overflow)
    );
    assert_eq!(gdi.text_extent(dc, b"A"), Ok(Point::new(4, 2)));
    gdi.save_dc(dc).unwrap();
    gdi.select_default_font(dc).unwrap();
    assert_eq!(gdi.delete_object(Object::Font(handle)), Err(Error::InUse));
    gdi.restore_dc(dc, -1).unwrap();
    assert_eq!(gdi.text_face(dc), Ok(b"Test".as_slice()));
}

#[test]
fn physical_mapping_modes_use_device_metrics_and_preserve_origins() {
    let mut gdi = Gdi::new();
    let metrics = DeviceMetrics::new(Point::new(720, 348), Point::new(240, 140)).unwrap();
    let dc = gdi.create_compatible_dc_with_metrics(metrics).unwrap();
    let memory_dc = gdi.create_compatible_dc().unwrap();
    assert_eq!(
        gdi.set_map_mode(memory_dc, MapMode::LoMetric),
        Err(Error::InvalidParameter)
    );
    assert_eq!(gdi.map_mode(memory_dc), Ok(MapMode::Text));
    assert_eq!(gdi.device_metrics(dc), Ok(Some(metrics)));
    let origin = Point::new(100_000, -100_000);
    gdi.set_window_origin(dc, origin).unwrap();
    gdi.set_viewport_origin(dc, Point::new(10, 20)).unwrap();
    for (mode, distance, result) in [
        (MapMode::LoMetric, 10, Point::new(13, 18)),
        (MapMode::HiMetric, 100, Point::new(13, 18)),
        (MapMode::LoEnglish, 100, Point::new(86, -43)),
        (MapMode::HiEnglish, 1_000, Point::new(86, -43)),
        (MapMode::Twips, 1_440, Point::new(86, -43)),
    ] {
        gdi.set_map_mode(dc, mode).unwrap();
        let mut points = [Point::new(origin.x + distance, origin.y + distance), origin];
        gdi.lp_to_dp(dc, &mut points).unwrap();
        assert_eq!(points, [result, Point::new(10, 20)]);
        let original = gdi.mapping(dc).unwrap();
        gdi.set_window_extent(dc, Point::new(0, 0)).unwrap();
        gdi.set_viewport_extent(dc, Point::new(100, 100)).unwrap();
        gdi.scale_viewport_extent(dc, Point::new(2, 3), Point::new(1, 1))
            .unwrap();
        assert_eq!(gdi.mapping(dc), Ok(original));
    }
    assert_eq!(
        gdi.offset_window_origin(dc, Point::new(i32::MAX, 0)),
        Err(Error::Overflow)
    );
    assert_eq!(gdi.window_origin(dc), Ok(origin));
    assert_eq!(
        gdi.offset_viewport_origin(dc, Point::new(-3, 10)),
        Ok(Point::new(10, 20))
    );
    assert_eq!(gdi.viewport_origin(dc), Ok(Point::new(7, 30)));
}

#[test]
fn isotropic_respects_physical_pixel_aspect_and_scale_is_transactional() {
    let mut gdi = Gdi::new();
    let metrics = DeviceMetrics::new(Point::new(120, 100), Point::new(60, 100)).unwrap();
    let dc = gdi.create_compatible_dc_with_metrics(metrics).unwrap();
    assert_eq!(gdi.set_map_mode(dc, MapMode::Isotropic), Ok(MapMode::Text));
    gdi.set_window_extent(dc, Point::new(10, 10)).unwrap();
    gdi.set_viewport_extent(dc, Point::new(-20, 40)).unwrap();
    assert_eq!(gdi.viewport_extent(dc), Ok(Point::new(-20, 10)));
    gdi.save_dc(dc).unwrap();
    assert_eq!(
        gdi.set_map_mode(dc, MapMode::Anisotropic),
        Ok(MapMode::Isotropic)
    );
    assert_eq!(
        gdi.scale_viewport_extent(dc, Point::new(1, 3), Point::new(4, 4)),
        Ok(Point::new(-20, 10)),
    );
    assert_eq!(gdi.viewport_extent(dc), Ok(Point::new(-5, 8)));
    let before = gdi.mapping(dc).unwrap();
    assert_eq!(
        gdi.scale_viewport_extent(dc, Point::new(1, 1), Point::new(0, 1)),
        Err(Error::InvalidParameter)
    );
    assert_eq!(gdi.mapping(dc), Ok(before));
    gdi.set_window_extent(dc, Point::new(1, 1)).unwrap();
    gdi.set_viewport_extent(dc, Point::new(2, i32::MIN))
        .unwrap();
    let original = [Point::new(1, 1), Point::new(i32::MAX, 1)];
    let mut points = original;
    assert_eq!(gdi.lp_to_dp(dc, &mut points), Err(Error::Overflow));
    assert_eq!(points, original);
    let mut points = [Point::new(2, i32::MIN)];
    gdi.dp_to_lp(dc, &mut points).unwrap();
    assert_eq!(points, [Point::new(1, 1)]);
    gdi.restore_dc(dc, -1).unwrap();
    assert_eq!(gdi.map_mode(dc), Ok(MapMode::Isotropic));
    assert_eq!(gdi.viewport_extent(dc), Ok(Point::new(-20, 10)));

    // All four factors approach the signed coordinate limit. Neither the
    // physical aspect comparison nor the adjustment may truncate to 64 bits.
    let extreme = DeviceMetrics::new(
        Point::new(i32::MAX, i32::MAX - 1),
        Point::new(i32::MAX, i32::MAX - 2),
    )
    .unwrap();
    let dc = gdi.create_compatible_dc_with_metrics(extreme).unwrap();
    assert_eq!(gdi.set_map_mode(dc, MapMode::Twips), Err(Error::Overflow));
    // No physical units need to be selected to use explicitly chosen extents.
    gdi.set_map_mode(dc, MapMode::Anisotropic).unwrap();
    gdi.set_window_extent(dc, Point::new(i32::MIN, i32::MAX))
        .unwrap();
    gdi.set_viewport_extent(dc, Point::new(i32::MIN, i32::MAX))
        .unwrap();
    let adjusted = gdi.mapping(dc).unwrap().isotropic(Some(extreme));
    assert_eq!(
        adjusted.viewport_extent(),
        Point::new(i32::MIN + 1, i32::MAX)
    );
}

#[test]
fn relative_lines_accumulate_logically_without_mutating_polyline_position() {
    let mut storage = [0; 36];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(6, 6, &mut storage).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.select_pen(dc, PenHandle::WHITE).unwrap();
    assert_eq!(gdi.set_rel_abs(dc, RelAbs::Relative), Ok(RelAbs::Absolute));
    gdi.move_to(dc, Point::new(1, 2)).unwrap();
    gdi.line_to(dc, Point::new(3, 0)).unwrap();
    assert_eq!(gdi.current_position(dc), Ok(Point::new(4, 2)));
    assert_eq!(gdi.get_pixel(dc, Point::new(3, 2)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 2)), Ok(ColorRef::BLACK));

    gdi.polyline(dc, &[Point::new(-3, 0), Point::new(3, 0), Point::new(0, 2)])
        .unwrap();
    assert_eq!(gdi.current_position(dc), Ok(Point::new(4, 2)));
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 2)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 3)), Ok(ColorRef::WHITE));
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::BLACK));

    gdi.save_dc(dc).unwrap();
    gdi.set_rel_abs(dc, RelAbs::Absolute).unwrap();
    gdi.restore_dc(dc, -1).unwrap();
    assert_eq!(gdi.rel_abs(dc), Ok(RelAbs::Relative));
    assert_eq!(
        gdi.polyline(
            dc,
            &[Point::new(0, 0), Point::new(0, 3), Point::new(i32::MAX, 0)]
        ),
        Err(Error::Overflow)
    );
    assert_eq!(gdi.get_pixel(dc, Point::new(4, 4)), Ok(ColorRef::BLACK));
}

#[test]
fn packed_bitmap_scaling_rejects_linear_indices_outside_the_32_bit_range() {
    let mut gdi = Gdi::new();
    let mut output = [0; 2];
    let large = BitmapInfo::new(65_536, 65_536, 1).unwrap();
    assert_eq!(
        gdi.create_scaled_packed_bitmap(large, &[], 1, 1, &mut output),
        Err(Error::Overflow)
    );
    let mono = BitmapInfo::new(1, 1, 1).unwrap();
    let mut output = [0; 2];
    assert_eq!(
        gdi.create_scaled_packed_bitmap(mono, &[0, 0], 65_536, 65_536, &mut output),
        Err(Error::Overflow)
    );
}
