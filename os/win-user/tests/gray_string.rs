use dcpu32_gdi::{BrushHandle, ColorRef, DcHandle, Error, Gdi};
use dcpu32_win_user::{GrayString, Point, Rect, User, COLOR_WINDOWTEXT};

#[test]
fn brush_mask_uses_the_requested_source_origin_and_polarity() {
    let user = User::new(4, 1);
    let mut mask = [0; 4];
    let canvas = ColorRef::rgb(10, 20, 30);
    let mut pixels = [canvas.raw(); 4];
    let mut gdi = Gdi::new();
    let src = gdi.create_compatible_dc().unwrap();
    let dst = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(4, 1, &mut mask).unwrap();
    gdi.select_bitmap(src, bitmap).unwrap();
    gdi.set_pixel(src, Point::new(2, 0), ColorRef::WHITE).unwrap();
    let output = gdi.create_bitmap(4, 1, &mut pixels).unwrap();
    gdi.select_bitmap(dst, output).unwrap();
    for black in [false, true] {
        gdi.fill_solid_rect(dst, Rect::new(0, 0, 4, 1), canvas).unwrap();
        user.blit_brush_mask(&mut gdi, dst, Rect::new(0, 0, 2, 1), src,
            Point::new(1, 0), Some(BrushHandle::WHITE), black).unwrap();
        let painted = usize::from(!black);
        for (x, pixel) in gdi.bitmap_pixels(output).unwrap().iter().enumerate() {
            assert_eq!(ColorRef::from_raw(*pixel), if x == painted { ColorRef::WHITE } else { canvas });
        }
    }
}

#[test]
fn gray_string_masks_the_glyphs_and_applies_oem_dc_colors() {
    let mut pixels = [0; 8 * 4];
    let mut storage = [0; 4];
    let mut scratch = Some(storage.as_mut_slice());
    let mut user = User::new(8, 4);
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(8, 4, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let canvas = ColorRef::rgb(11, 22, 33);
    let ink = ColorRef::rgb(90, 110, 125);
    let attribute = ColorRef::rgb(10, 70, 180);
    gdi.fill_solid_rect(dc, Rect::new(0, 0, 8, 4), canvas).unwrap();
    gdi.set_text_color(dc, attribute).unwrap();
    gdi.set_background_color(dc, attribute).unwrap();
    gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
    gdi.intersect_clip_rect(dc, Rect::new(2, 0, 7, 4)).unwrap();
    user.set_sys_colors(&[(COLOR_WINDOWTEXT, ink)]).unwrap();

    let mut output = |gdi: &mut Gdi<'_>, memory: DcHandle, data: &[u8], count| {
        assert_eq!((data, count), (&b"AB\0C"[..], 2));
        gdi.fill_solid_rect(memory, Rect::new(0, 0, 3, 2), ColorRef::BLACK)?;
        Ok(true)
    };
    assert_eq!(
        user.gray_string(
            &mut gdi,
            dc,
            dc,
            GrayString {
                data: b"AB\0C",
                count: 0,
                origin: Point::new(1, 1),
                size: Point::new(4, 2),
                brush: None,
            },
            Some(&mut output),
            &mut scratch,
        ),
        Ok(true),
    );
    assert_eq!(scratch.as_ref().unwrap().len(), 4);
    assert_eq!(gdi.text_color(dc), Ok(ColorRef::BLACK));
    assert_eq!(gdi.background_color(dc), Ok(ColorRef::WHITE));
    assert_eq!(gdi.select_brush(dc, BrushHandle::BLACK), Ok(BrushHandle::WHITE));
    let output = gdi.bitmap_pixels(bitmap).unwrap();
    for (index, &color) in output.iter().enumerate() {
        let expected = if [11, 18].contains(&index) { ink } else { canvas };
        assert_eq!(ColorRef::from_raw(color), expected, "pixel {index}");
    }
}

#[test]
fn gray_string_reuses_its_scratch_after_callback_false_or_failure() {
    let mut pixels = [0; 5 * 4];
    let mut storage = [0; 4];
    let mut scratch = Some(storage.as_mut_slice());
    let user = User::new(5, 4);
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(5, 4, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let mut callback = |gdi: &mut Gdi<'_>, memory: DcHandle, _: &[u8], count| {
        gdi.fill_solid_rect(memory, Rect::new(0, 0, 2, 2), ColorRef::BLACK)?;
        if count == 42 {
            return Err(Error::Aborted);
        }
        gdi.set_viewport_origin(memory, Point::new(1, 0))?;
        Ok(false)
    };
    for (count, expected) in [(7, Ok(false)), (42, Err(Error::Aborted)), (-1, Ok(false))] {
        assert_eq!(
            user.gray_string(
                &mut gdi,
                dc,
                dc,
                GrayString {
                    data: &[],
                    count,
                    origin: Point::new(1, 1),
                    size: Point::new(2, 2),
                    brush: Some(BrushHandle::WHITE),
                },
                Some(&mut callback),
                &mut scratch,
            ),
            expected,
        );
        assert_eq!(scratch.as_ref().unwrap().len(), 4);
        let output = gdi.bitmap_pixels(bitmap).unwrap();
        for (index, &color) in output.iter().enumerate() {
            let white = count == -1 && [6, 7, 11, 12].contains(&index);
            assert_eq!(color, if white { ColorRef::WHITE.raw() } else { 0 });
        }
    }
}

#[test]
fn buffered_text_caps_gdi_measurement_and_output_at_the_same_byte() {
    use dcpu32_gdi::font::RasterFont;
    use dcpu32_win_user::{buffered_text_extent, buffered_text_out};

    let mut pixels = [0; 32 * 16];
    let mut gdi = Gdi::new();
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(32, 16, &mut pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let font = RasterFont::parse(include_bytes!("../../gdi/tests/fixtures/probe.fnt")).unwrap();
    let font = gdi.create_raster_font(font).unwrap();
    gdi.select_font(dc, font).unwrap();
    let mut text = [b'A'; 129];
    text[0] = 0;
    for len in [0, 1, 127, 128, 129] {
        assert_eq!(buffered_text_extent(&gdi, dc, &text[..len]), gdi.text_extent(dc, &text[..len.min(128)]));
    }
    let extent = gdi.text_extent(dc, &text[..128]).unwrap();
    let origin = Point::new(-extent.x, 0);
    gdi.fill_solid_rect(dc, Rect::new(0, 0, 32, 16), ColorRef::WHITE).unwrap();
    buffered_text_out(&mut gdi, dc, origin, &text).unwrap();
    assert!(gdi.bitmap_pixels(bitmap).unwrap().iter().all(|&p| p == ColorRef::WHITE.raw()));
    gdi.text_out(dc, origin, &text).unwrap();
    assert!(gdi.bitmap_pixels(bitmap).unwrap().iter().any(|&p| p != ColorRef::WHITE.raw()));
}
