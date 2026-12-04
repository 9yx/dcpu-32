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

    gdi.set_bitmap_pixels(bitmap, &[bg.raw(); 32]).unwrap();
    assert_eq!(user.draw_static_output(&mut gdi, dc, dcpu32_win_user::StaticOutput::Icon(handle)), Ok(false));
    assert_eq!(&gdi.bitmap_pixels(bitmap).unwrap()[..4], &expected);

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
fn dialog_static_icons_resolve_names_and_numbers_and_use_display_metrics() {
    use dcpu32_win_user::{DialogSpec, DialogTemplate, DialogUnits};

    let resources = Resources::parse(MODULE).unwrap();
    let mut bytes = 0x1000_0000u32.to_le_bytes().to_vec();
    bytes.push(3);
    for word in [4i16, 4, 76, 76] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0, 0, 0]);
    for (x, y, id, title) in [
        (2i16, 2i16, 11u16, &b"GLYPH\0"[..]),
        (36, 2, 12, &b"\xff\x01\x00"[..]),
        (2, 36, 13, &b"missing\0"[..]),
    ] {
        for word in [x, y, 0, -4] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(id.to_le_bytes());
        bytes.extend(0x5000_0003u32.to_le_bytes());
        bytes.push(0x82);
        bytes.extend_from_slice(title);
        bytes.push(0);
    }
    let mut user = User::new(720, 348);
    let dialog = user.create_dialog_from_template(
        &resources,
        DialogTemplate::parse(&bytes).unwrap(),
        DialogSpec { owner: None, units: DialogUnits::new(4, 8).unwrap(), procedure: None },
    ).unwrap();
    let mut pixels = vec![0; 720 * 348];
    let mut gdi = Gdi::new();
    let bitmap = gdi.create_bitmap(720, 348, &mut pixels).unwrap();
    let display = gdi.create_dc(DeviceProfile::Hercules, bitmap).unwrap();
    let (white, black) = (ColorRef::WHITE, ColorRef::BLACK);
    for (id, expected) in [(11, [white, black, black, white]), (12, [white, white, black, black]), (13, [white; 4])] {
        let icon = user.get_dlg_item(dialog, id).unwrap().unwrap();
        assert_eq!(user.get_client_rect(icon), Ok(Rect::new(0, 0, 32, 32)));
        let style = user.get_window_long(icon, dcpu32_win_user::GWL_STYLE).unwrap();
        assert_eq!(style & 0x1f, 3);
        let text = style & !0x1f;
        assert_eq!(user.set_window_long(icon, dcpu32_win_user::GWL_STYLE, text), Ok(style));
        assert_eq!(user.set_window_long(icon, dcpu32_win_user::GWL_STYLE, style), Ok(text));
        let origin = user.client_to_screen(icon, Point::default()).unwrap();
        user.paint(icon, &mut gdi, display, |_, _, _| unreachable!()).unwrap();
        for (x, color) in expected.into_iter().enumerate() {
            assert_eq!(gdi.get_pixel(display, Point::new(origin.x + x as i32, origin.y)), Ok(color));
        }
    }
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
        .register_class_fields(
            dcpu32_win_user::ClassSelector::Name(b"Icons"),
            Class {
                procedure: User::def_window_proc,
            },
            dcpu32_win_user::ClassRegistration { icon: Some(icon), ..Default::default() },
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
    assert_eq!(user.get_class_word(window, GCW_HICON), Ok(icon.raw()));
    assert_eq!(user.set_class_word(window, GCW_HICON, u32::MAX), Err(Error::InvalidResource));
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
    assert_eq!(user.set_class_word(window, GCW_HICON, 0), Ok(icon.raw()));
    assert_eq!(user.get_class_word(window, GCW_HICON), Ok(0));
    assert_eq!(user.set_class_icon(class, Some(icon)), Ok(None));
    assert_eq!(user.set_class_word(window, GCW_HICON, 0), Ok(icon.raw()));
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
