use dcpu32_gdi::{DeviceProfile, Error as GdiError, Gdi};
use dcpu32_win_user::{
    resources::{bitmap_resource, load_bitmap, ResourceId, Resources},
    Error,
};

const MODULE: &[u8; 232] = include_bytes!("fixtures/bitmap-resource.ne");

#[test]
fn numeric_bitmap_retains_its_rows_and_padding() {
    let resources = Resources::parse(MODULE).unwrap();
    let id = ResourceId::Number(1);
    let resource = bitmap_resource(&resources, id).unwrap().unwrap();
    let info = resource.info(DeviceProfile::Hercules).unwrap();
    assert_eq!((info.width, info.height, info.width_bytes), (7, 3, 4));
    let mut pixels = [0; 12];
    let mut rest = [0; 1];
    let mut gdi = Gdi::new();
    let bitmap = load_bitmap(
        Some(&resources),
        None,
        id,
        DeviceProfile::Hercules,
        &mut gdi,
        &mut pixels,
    )
    .unwrap()
    .unwrap();
    assert_eq!(gdi.bitmap_dimensions(bitmap), Ok((7, 3)));
    assert_eq!(
        gdi.delete_packed_bitmap(bitmap).unwrap(),
        &MODULE[0xc0..0xcc]
    );
    assert!(load_bitmap(
        Some(&resources),
        None,
        ResourceId::Number(2),
        DeviceProfile::Hercules,
        &mut gdi,
        &mut rest,
    )
    .unwrap()
    .is_none());
}

#[test]
fn application_has_priority_over_the_display_driver() {
    let driver = Resources::parse(MODULE).unwrap();
    let no_bitmaps = Resources::parse(include_bytes!("fixtures/string-table.ne")).unwrap();
    let mut file = *MODULE;
    file[0xc0] = 0x70;
    let application = Resources::parse(&file).unwrap();
    let mut buffers = [[0; 12]; 3];
    let mut gdi = Gdi::new();
    for ((module, expected), storage) in [
        (Some(&application), 0x70),
        (Some(&no_bitmaps), 0x80),
        (None, 0x80),
    ]
    .into_iter()
    .zip(&mut buffers)
    {
        let id = ResourceId::Number(1);
        let bitmap = load_bitmap(
            module,
            Some(&driver),
            id,
            DeviceProfile::Hercules,
            &mut gdi,
            storage,
        )
        .unwrap()
        .unwrap();
        assert_eq!(gdi.delete_packed_bitmap(bitmap).unwrap()[0], expected);
    }
}

#[test]
fn named_bitmap_scaling_uses_oem_color_on_color_and_releases_the_temporary_dc() {
    let resources = Resources::parse(MODULE).unwrap();
    let resource = bitmap_resource(&resources, ResourceId::Name(b"SAMPLE"))
        .unwrap()
        .unwrap();
    let memory = resource.info(DeviceProfile::MemoryRgb).unwrap();
    let hgc = resource.info(DeviceProfile::Hercules).unwrap();
    assert_eq!(
        (memory.width, memory.height, memory.packed_len()),
        (8, 4, Ok(8))
    );
    assert_eq!((hgc.width, hgc.height, hgc.packed_len()), (4, 2, Ok(4)));
    let mut raw = [0; 8];
    let mut too_small = [0; 3];
    let mut scaled = [0xff; 4];
    let mut gdi = Gdi::new();
    let mut other_contexts = Vec::new();
    while let Ok(dc) = gdi.create_compatible_dc() {
        other_contexts.push(dc);
    }
    gdi.delete_dc(other_contexts.pop().unwrap()).unwrap();
    assert_eq!(
        resource.create(DeviceProfile::Hercules, &mut gdi, &mut too_small),
        Err(Error::Graphics(GdiError::InvalidParameter))
    );
    let scaled = resource
        .create(DeviceProfile::Hercules, &mut gdi, &mut scaled)
        .unwrap();
    assert_eq!(
        gdi.delete_packed_bitmap(scaled).unwrap(),
        [0x50, 0, 0xa0, 0]
    );
    assert!(gdi.create_compatible_dc().is_ok());
    let raw = resource
        .create(DeviceProfile::MemoryRgb, &mut gdi, &mut raw)
        .unwrap();
    assert_eq!(gdi.delete_packed_bitmap(raw).unwrap(), &MODULE[0xe0..]);
}

#[test]
fn malformed_bitmap_headers_and_truncated_rasters_are_rejected() {
    let id = ResourceId::Number(1);
    for (offset, value) in [
        (0xb0, 0),
        (0xb2, 1),
        (0xb4, 0),
        (0xb8, 1),
        (0xba, 0),
        (0x8c, 22),
    ] {
        let mut module = *MODULE;
        module[offset] = value;
        let resources = Resources::parse(&module).unwrap();
        assert!(matches!(
            bitmap_resource(&resources, id),
            Err(Error::InvalidResource)
        ));
    }
}
