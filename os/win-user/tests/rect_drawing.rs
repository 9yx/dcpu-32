use dcpu32_gdi::{
    BrushHandle, ColorRef, DeviceProfile, Gdi, MapMode, Point, Rect, Rop2, Rop3,
};
use dcpu32_win_user::rects::{fill_rect, frame_rect, invert_rect};

#[test]
fn rectangle_drawing_uses_logical_coordinates_clipping_and_raster_operations() {
    let mut pixels = [0; 28 * 22];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(28, 22, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    gdi.set_map_mode(dc, MapMode::Anisotropic).unwrap();
    gdi.set_window_extent(dc, Point::new(1, 1)).unwrap();
    gdi.set_viewport_extent(dc, Point::new(3, 2)).unwrap();
    gdi.set_viewport_origin(dc, Point::new(2, 3)).unwrap();
    gdi.intersect_clip_rect(dc, Rect::new(1, 0, 8, 8)).unwrap();
    gdi.set_rop2(dc, Rop2::NOP).unwrap();
    gdi.select_brush(dc, BrushHandle::NULL).unwrap();
    let ink = ColorRef::rgb(160, 40, 20);
    let brush = gdi.create_solid_brush(ink).unwrap();

    fill_rect(&mut gdi, dc, Rect::new(0, 1, 3, 4), brush).unwrap();
    frame_rect(&mut gdi, dc, Rect::new(3, 2, 7, 7), BrushHandle::WHITE).unwrap();
    invert_rect(&mut gdi, dc, Rect::new(4, 3, 5, 4)).unwrap();
    invert_rect(&mut gdi, dc, Rect::new(7, 7, 1, 1)).unwrap();
    fill_rect(&mut gdi, dc, Rect::new(1, 1, 7, 7), BrushHandle::NULL).unwrap();
    assert_eq!(
        frame_rect(
            &mut gdi,
            dc,
            Rect::new(1, 0, 6, i32::MAX),
            BrushHandle::WHITE
        ),
        Err(dcpu32_gdi::Error::Overflow.into())
    );
    assert_eq!(
        gdi.select_brush(dc, BrushHandle::BLACK),
        Ok(BrushHandle::NULL)
    );

    let pixels = gdi.bitmap_pixels(bitmap).unwrap();
    let pixel = |x: usize, y: usize| ColorRef::from_raw(pixels[y * 28 + x]);
    assert_eq!(pixel(5, 3), ColorRef::BLACK);
    assert_eq!(pixel(4, 6), ColorRef::BLACK);
    assert_eq!(pixel(5, 6), ink);
    assert_eq!(pixel(10, 11), ColorRef::BLACK);
    assert_eq!(pixel(13, 13), ColorRef::WHITE);
    assert_eq!(pixel(14, 13), ColorRef::BLACK);
    assert_eq!(pixel(15, 10), ColorRef::WHITE);
    assert_eq!(pixel(15, 14), ColorRef::BLACK);
    assert_eq!(pixel(15, 15), ColorRef::WHITE);
    assert_eq!(pixel(22, 13), ColorRef::WHITE);
    assert_eq!(pixel(23, 13), ColorRef::BLACK);
}

#[test]
fn frame_uses_the_same_brush_phase_on_each_edge_and_for_one_unit_rectangles() {
    let backdrop = ColorRef::rgb(100, 100, 100);
    let mut pixels = [backdrop.raw(); 16 * 10];
    let mut pattern = [0; 64];
    for row in pattern.chunks_exact_mut(8) {
        row.copy_from_slice(&[0, 0xffffff, 0, 0xffffff, 0, 0xffffff, 0, 0xffffff]);
    }
    let mut gdi = Gdi::new();
    let tile = gdi.create_bitmap(8, 8, &mut pattern).unwrap();
    let brush = gdi.create_pattern_brush(tile).unwrap();
    let bitmap = gdi.create_bitmap(16, 10, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    gdi.set_brush_origin(dc, Point::new(3, 1)).unwrap();

    fill_rect(&mut gdi, dc, Rect::new(2, 0, 8, 1), brush).unwrap();
    frame_rect(&mut gdi, dc, Rect::new(2, 2, 8, 6), brush).unwrap();
    frame_rect(&mut gdi, dc, Rect::new(2, 7, 8, 8), brush).unwrap();
    frame_rect(&mut gdi, dc, Rect::new(7, 8, 8, 10), brush).unwrap();

    let pixels = gdi.bitmap_pixels(bitmap).unwrap();
    let pixel = |x: usize, y: usize| pixels[y * 16 + x];
    assert_ne!(pixel(2, 0), pixel(3, 0));
    for x in 2..8 {
        for y in [2, 5, 7] {
            assert_eq!(pixel(x, y), pixel(x, 0));
        }
    }
    for y in 3..5 {
        assert_eq!(pixel(2, y), pixel(2, 0));
        assert_eq!(pixel(7, y), pixel(7, 0));
        assert_eq!(pixel(4, y), backdrop.raw());
    }
    assert_eq!(pixel(7, 9), pixel(7, 0));
    assert_eq!(pixel(8, 5), backdrop.raw());
}

#[test]
fn metafiles_record_rectangles_without_leaking_a_failed_brush_change() {
    let mut buffer = [0; 512];
    let mut short = [0; 100];
    let mut pixels = [0; 16 * 8];
    let mut gdi = Gdi::new();
    let record = gdi.create_metafile(&mut buffer).unwrap();
    gdi.select_brush(record, BrushHandle::BLACK).unwrap();
    frame_rect(&mut gdi, record, Rect::new(0, 0, 5, 5), BrushHandle::WHITE).unwrap();
    fill_rect(&mut gdi, record, Rect::new(6, 0, 9, 5), BrushHandle::WHITE).unwrap();
    invert_rect(&mut gdi, record, Rect::new(7, 1, 8, 2)).unwrap();
    gdi.pat_blt(record, Rect::new(3, 3, 5, 5), Rop3::PATCOPY)
        .unwrap();
    let metafile = gdi.close_metafile(record).unwrap();

    let record = gdi.create_metafile(&mut short).unwrap();
    gdi.select_brush(record, BrushHandle::BLACK).unwrap();
    assert_eq!(
        fill_rect(
            &mut gdi,
            record,
            Rect::new(10, 0, 13, 3),
            BrushHandle::WHITE
        ),
        Err(dcpu32_gdi::Error::Capacity.into())
    );
    gdi.pat_blt(record, Rect::new(14, 0, 16, 2), Rop3::PATCOPY)
        .unwrap();
    let partial = gdi.close_metafile(record).unwrap();

    let bitmap = gdi.create_bitmap(16, 8, &mut pixels).unwrap();
    let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    gdi.play_metafile(dc, metafile).unwrap();
    gdi.set_pixel(dc, Point::new(14, 0), ColorRef::WHITE)
        .unwrap();
    gdi.play_metafile(dc, partial).unwrap();
    let pixel = |x, y| gdi.get_pixel(dc, Point::new(x, y)).unwrap();
    assert_eq!(pixel(0, 4), ColorRef::WHITE);
    assert_eq!(pixel(1, 2), ColorRef::BLACK);
    assert_eq!(pixel(4, 4), ColorRef::BLACK);
    assert_eq!(pixel(6, 1), ColorRef::WHITE);
    assert_eq!(pixel(7, 1), ColorRef::BLACK);
    assert_eq!(pixel(10, 0), ColorRef::BLACK);
    assert_eq!(pixel(14, 0), ColorRef::BLACK);
}
