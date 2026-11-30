use dcpu32_gdi::{ColorRef, DeviceProfile, Gdi};
use dcpu32_win_user::{
    icon_size,
    resources::{ResourceId, Resources},
    Class, Error, Point, Rect, User, WindowSpec, GCW_HICON, SM_CXICON, SM_CYICON,
};

const MODULE: &[u8; 1294] = include_bytes!("fixtures/icon-resource.ne");

#[test]
fn draw_icon_combines_msb_first_masks_and_preserves_dc_colors() {
    let resources = Resources::parse(MODULE).unwrap();
    let mut user = User::new(80, 60);
    let id = ResourceId::Name(b"GLYPH");
    let handle = user
        .load_icon(None, Some(&resources), id, DeviceProfile::Hercules)
        .unwrap()
        .unwrap();
    assert_eq!(
        user.load_icon(Some(&resources), None, id, DeviceProfile::Hercules),
        Ok(Some(handle))
    );
    assert_eq!(user.icon_dimensions(handle), Ok(Point::new(8, 4)));

    let bg = ColorRef::rgb(0x12, 0x45, 0x89);
    let inverse = ColorRef::from_raw(bg.raw() ^ ColorRef::WHITE.raw());
    let expected = [
        bg.raw(),
        inverse.raw(),
        ColorRef::BLACK.raw(),
        ColorRef::WHITE.raw(),
    ];
    let mut pixels = [bg.raw(); 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(8, 4, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.set_text_color(dc, inverse).unwrap();
    gdi.set_background_color(dc, bg).unwrap();
    user.draw_icon(handle, &mut gdi, dc, Point::new(0, 0))
        .unwrap();
    assert_eq!(&gdi.bitmap_pixels(bitmap).unwrap()[..4], &expected);
    assert_eq!(gdi.text_color(dc), Ok(inverse));
    assert_eq!(gdi.background_color(dc), Ok(bg));

    let mut recording = [0; 640];
    let record = gdi.create_metafile(&mut recording).unwrap();
    user.draw_icon(handle, &mut gdi, record, Point::new(0, 0))
        .unwrap();
    let file = gdi.close_metafile(record).unwrap();
    gdi.set_bitmap_pixels(bitmap, &[bg.raw(); 32]).unwrap();
    gdi.play_metafile(dc, file).unwrap();
    assert_eq!(&gdi.bitmap_pixels(bitmap).unwrap()[..4], &expected);
    assert_eq!(gdi.text_color(dc), Ok(inverse));
    assert_eq!(gdi.background_color(dc), Ok(bg));
    gdi.set_bitmap_pixels(bitmap, &[bg.raw(); 32]).unwrap();
    gdi.intersect_clip_rect(dc, Rect::new(1, 0, 3, 1)).unwrap();
    user.draw_icon(handle, &mut gdi, dc, Point::new(0, 0))
        .unwrap();
    assert_eq!(
        &gdi.bitmap_pixels(bitmap).unwrap()[..4],
        &[bg.raw(), inverse.raw(), 0, bg.raw()]
    );
}

#[test]
fn hercules_compacts_both_masks_and_reports_the_nominal_size() {
    let resources = Resources::parse(MODULE).unwrap();
    let mut user = User::new(80, 60);
    let id = ResourceId::Number(1);
    let hgc = user
        .load_icon(Some(&resources), None, id, DeviceProfile::Hercules)
        .unwrap()
        .unwrap();
    let rgb = user
        .load_icon(Some(&resources), None, id, DeviceProfile::MemoryRgb)
        .unwrap()
        .unwrap();
    assert_ne!(hgc, rgb);
    assert_eq!(
        user.icon_dimensions(hgc),
        Ok(icon_size(DeviceProfile::Hercules))
    );
    assert_eq!(
        user.icon_dimensions(rgb),
        Ok(icon_size(DeviceProfile::MemoryRgb))
    );
    assert_eq!(user.get_system_metrics(SM_CXICON), 32);
    assert_eq!(user.get_system_metrics(SM_CYICON), 32);
    let mut pixels = [0x12_45_89; 32 * 32];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(32, 32, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    user.draw_icon(hgc, &mut gdi, dc, Point::new(0, 0)).unwrap();
    assert_eq!(
        &gdi.bitmap_pixels(bitmap).unwrap()[..4],
        &[0x00ff_ffff, 0x12_45_89, 0, 0xed_ba_76]
    );
}

#[test]
fn class_icon_replaces_the_default_glyph_when_minimized() {
    let resources = Resources::parse(MODULE).unwrap();
    let mut user = User::new(120, 100);
    let icon = user
        .load_icon(
            Some(&resources),
            None,
            ResourceId::Name(b"glyph"),
            DeviceProfile::Hercules,
        )
        .unwrap()
        .unwrap();
    let class = user
        .register_class(
            b"Icons",
            Class {
                procedure: User::def_window_proc,
            },
        )
        .unwrap();
    let window = user
        .create_window(WindowSpec {
            class,
            parent: None,
            rect: Rect::new(0, 0, 50, 50),
            title: b"",
            visible: true,
        })
        .unwrap();
    assert_eq!(user.set_class_icon(class, Some(icon)), Ok(None));
    assert_eq!(user.get_class_word(window, GCW_HICON), Ok(icon.raw()));
    user.close_window(window).unwrap();
    let rect = user.get_window_rect(window).unwrap();
    let mut pixels = [0; 120 * 100];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(120, 100, &mut pixels).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    user.paint(window, &mut gdi, dc, |_, _, _| {
        panic!("icon replaces client drawing")
    })
    .unwrap();
    let index = (rect.top as usize + 2) * 120 + rect.left as usize + 3;
    assert_eq!(
        &gdi.bitmap_pixels(bitmap).unwrap()[index..index + 4],
        &[0, 0x00ff_ffff, 0, 0x00ff_ffff]
    );
    assert_eq!(user.set_class_icon(class, None), Ok(Some(icon)));
    assert_eq!(user.get_class_word(window, GCW_HICON), Ok(0));
}

#[test]
fn rejects_truncated_second_mask_and_invalid_stride() {
    let mut user = User::new(80, 60);
    for (offset, value) in [(0xca, 1), (0x8c, 29), (0xc0, 3), (0xc6, 0)] {
        let mut file = *MODULE;
        file[offset] = value;
        let resources = Resources::parse(&file).unwrap();
        assert_eq!(
            user.load_icon(
                Some(&resources),
                None,
                ResourceId::Name(b"glyph"),
                DeviceProfile::Hercules
            ),
            Err(Error::InvalidResource)
        );
    }
}
