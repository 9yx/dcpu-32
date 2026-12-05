//! Run with OS2_FONTS_DLL pointing to OS2/DLL/FONTS.DLL from Disk03.img.
use dcpu32_gpi::{font::ImageFont, Gpi, Point, Rgb};

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn metafile_replays_inline_font_creation_and_deletion_in_order() {
    use dcpu32_gpi::{
        logical_font::{FontAttrs, FontCatalog},
        metafile::{Metafile, PlayMetafile},
        segments::SegmentStore,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [1002, 1005].map(|id| ImageFont::from_module(&bytes, id).unwrap());
    let catalog = FontCatalog { public: &[], private: &fonts };
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut wire = Vec::new();
    let mut field = |kind: u16, data: &[u8]| {
        wire.extend_from_slice(&((data.len() + 8) as u16).to_be_bytes());
        wire.push(0xd3);
        wire.extend_from_slice(&kind.to_be_bytes());
        wire.extend_from_slice(&[0; 3]);
        wire.extend_from_slice(data);
    };
    field(0xa8a8, &[]);
    field(0xa8bb, &[]);
    let mut create = [0; 76];
    create[..6].copy_from_slice(&[0xfe, 0xd5, 0, 72, 2, 0]);
    create[6..14].copy_from_slice(b"NEW FONT");
    create[14] = 18;
    create[18] = 58;
    create[22..26].copy_from_slice(&1u32.to_le_bytes()); // Source lMatch must not select font zero on import.
    let face = fonts[1].face();
    create[26..26 + face.len()].copy_from_slice(face);
    field(0xeebb, &create);
    field(0xeebb, &[0x38, 18, 0xb1, 2, b'A', b'g', 0x38, 0]);
    field(0xeebb, &[0xfe, 0xd5, 0, 6, 3, 0, 18, 0, 0, 0]);
    field(0xa9bb, &[]);
    field(0xa9a8, &[]);
    let mut metafile = Metafile::load(&mut wire).unwrap();
    let start = Point::new(1, 2);
    let mut rgb = [0; 32 * 24];
    let mut actual = Gpi::new(&mut rgb, 32, 24, &palette).unwrap();
    actual.set_font_catalog(catalog).unwrap();
    let old_attrs = FontAttrs { match_id: 1, ..FontAttrs::default() };
    actual.create_log_font(18, Some(*b"OLD FONT"), &old_attrs).unwrap();
    let mut segments = SegmentStore::new();
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 0], renumbered_segments: None, description: &mut [], scratch: &mut [0; 128],
    };
    for (import, font) in [(0, &fonts[0]), (3, &fonts[1])] {
        let mut pixels = [0; 32 * 24];
        let mut direct = Gpi::new(&mut pixels, 32, 24, &palette).unwrap();
        direct.char_string_at(start, font, b"Ag").unwrap();
        actual.erase();
        actual.set_position(start).unwrap();
        request.options = if import == 0 { &[0, 0, 0, 0] } else { &[0, 0, 0, 3] };
        metafile.play_with_options(&mut actual, &mut segments, &mut request).unwrap();
        assert_eq!(actual.pixels(), direct.pixels());
        assert_eq!(actual.position(), direct.position());
        assert_eq!(actual.number_set_ids(), usize::from(import == 0));
    }
    metafile.set_bits(16 + 8 + 14, &[255]).unwrap();
    actual.erase();
    assert!(metafile.play_with_options(&mut actual, &mut segments, &mut request).is_err());
    assert!(actual.pixels().iter().all(|&pel| pel == 0));
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn metafile_catalog_contains_unused_logical_fonts_at_start_of_graphics() {
    use dcpu32_gpi::{
        device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS},
        logical_font::{FontAttrs, FontCatalog},
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [1002, 1005].map(|id| ImageFont::from_module(&bytes, id).unwrap());
    let mut storage = [0; 1536];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let size = Point::new(1, 1);
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.set_font_catalog(FontCatalog { public: &[], private: &fonts }).unwrap();
    ps.create_log_font(254, Some(*b"COURIER "), &FontAttrs { match_id: 1, code_page: 437, ..FontAttrs::default() }).unwrap();
    ps.create_log_font(3, Some(*b"OTHER   "), &FontAttrs { match_id: 2, ..FontAttrs::default() }).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    ps.delete_set_id(3).unwrap();
    ps.set_pel_at(Point::default()).unwrap();
    let metafile = dc.close_metafile().unwrap();
    let mut catalog = metafile.mapped_fonts().unwrap();
    assert_eq!(catalog.read().unwrap().unwrap().local_id, 0);
    for (id, name, face, cp) in [(3, *b"OTHER   ", fonts[1].face(), 0), (254, *b"COURIER ", fonts[0].face(), 437)] {
        let font = catalog.read().unwrap().unwrap();
        let attrs = FontAttrs::parse(&font.attributes).unwrap();
        assert_eq!((font.local_id, font.name, attrs.face, attrs.code_page), (id, name, face, cp));
    }
    assert!(catalog.read().unwrap().is_none());
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn metafile_restores_character_set_without_a_following_text_order() {
    use dcpu32_gpi::{
        device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS},
        logical_font::{FontAttrs, FontCatalog},
        metafile::PlayMetafile,
        pmgre::CHAR_SET_MASK,
        segments::SegmentStore,
        AM_NOPRESERVE, AM_PRESERVE,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [1002, 1005].map(|id| ImageFont::from_module(&bytes, id).unwrap());
    let catalog = FontCatalog { public: &[], private: &fonts };
    for resume in [false, true] {
        let mut storage = [0; 1536];
        let device = NativeDc::default();
        let mut slot = None;
        let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
        let size = Point::new(1, 1);
        dc.open(OD_METAFILE, &mut DeviceOpen { pixels: None, size, colors: &[] }).unwrap();
        let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
        ps.set_font_catalog(catalog).unwrap();
        for (id, name, match_id) in [(31, *b"PRIOR   ", 1), (32, *b"CURRENT ", 2)] {
            ps.create_log_font(id, Some(name), &FontAttrs { match_id, ..FontAttrs::default() }).unwrap();
        }
        ps.set_char_set(31).unwrap();
        dc.open_metafile(&mut MetafileOpen { storage: Some(&mut storage), description: b"" }).unwrap();
        let ps = dc.presentation().unwrap();
        ps.set_attr_mode(AM_PRESERVE).unwrap();
        let mut bundle = [0; 14];
        bundle[12] = 32;
        ps.set_attrs(2, CHAR_SET_MASK | 1, 0, &bundle).unwrap();
        ps.pop_attributes(1).unwrap();
        assert_eq!(ps.char_set(), 32);
        ps.pop_attributes(1).unwrap();
        ps.set_attr_mode(AM_NOPRESERVE).unwrap();
        assert_eq!(ps.char_set(), 31);
        if resume {
            dc.set_metafile_recording(false).unwrap();
            let ps = dc.presentation().unwrap();
            ps.create_log_font(33, Some(*b"CURRENT "), &FontAttrs { match_id: 2, ..FontAttrs::default() }).unwrap();
            ps.set_char_set(33).unwrap();
            dc.set_metafile_recording(true).unwrap();
        }
        let metafile = dc.close_metafile().unwrap();
        let mut mapped = metafile.mapped_fonts().unwrap();
        assert_eq!(mapped.read().unwrap().unwrap().local_id, 0);
        assert_eq!(mapped.read().unwrap().unwrap().name, *b"PRIOR   ");
        assert_eq!(mapped.read().unwrap().unwrap().name, *b"CURRENT ");
        if resume {
            assert_eq!(mapped.read().unwrap().unwrap().local_id, 33);
        }
        assert!(mapped.read().unwrap().is_none());
        let mut pixels = [0];
        let mut replay = Gpi::new(&mut pixels, 1, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
        replay.set_font_catalog(catalog).unwrap();
        let mut request = PlayMetafile {
            printer: None, options: &[0, 0, 0, 3], renumbered_segments: None, description: &mut [], scratch: &mut [0; 768],
        };
        metafile.play_with_options(&mut replay, &mut SegmentStore::new(), &mut request).unwrap();
        assert_eq!(replay.char_set(), if resume { 33 } else { 31 });
        assert_eq!(replay.current_font().unwrap().face(), fonts[usize::from(resume)].face());
    }
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn metafile_records_character_paint_without_recoloring_other_primitives() {
    use dcpu32_gpi::{
        device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS},
        logical_font::FontCatalog,
        AM_NOPRESERVE, AM_PRESERVE,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1002).unwrap()];
    let catalog = FontCatalog { public: &[], private: &fonts };
    let palette = [Rgb::BLACK, Rgb::WHITE, Rgb::from_u32(0xff0000), Rgb::from_u32(0x00ff00), Rgb::from_u32(0x0000ff)];
    let size = Point::new(32, 24);
    let sample = Point::new(30, 20);
    let mut storage = [0; 1536];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    let draw = |ps: &mut Gpi<'_>| {
        ps.set_foreground(4).unwrap();
        ps.set_background(1).unwrap();
        ps.set_attr_mode(AM_PRESERVE).unwrap();
        let bundle = [2, 0, 0, 0, 7, 0, 0, 0, 4, 0, 2, 0];
        ps.set_attrs(2, 0xf, 0, &bundle).unwrap();
        ps.char_string_at(Point::new(1, 1), None, b"AB").unwrap();
        ps.set_pel_at(sample).unwrap();
        ps.pop_attributes(4).unwrap();
        ps.set_attr_mode(AM_NOPRESERVE).unwrap();
        ps.char_string_at(Point::new(1, 12), None, b"AB").unwrap();
    };
    let record = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    record.set_font_catalog(catalog).unwrap();
    draw(record);
    let metafile = dc.close_metafile().unwrap();
    let paint = [0x54, 6, 1, 2, 0, 2, 0, 0];
    assert!(metafile.bytes().windows(paint.len()).any(|field| field == paint));
    let mut expected = [4; 32 * 24];
    let mut direct = Gpi::new(&mut expected, 32, 24, &palette).unwrap();
    direct.set_font_catalog(catalog).unwrap();
    draw(&mut direct);
    assert_eq!(direct.pel_at(sample).unwrap(), palette[3]);
    let mut actual = [4; 32 * 24];
    let mut replay = Gpi::new(&mut actual, 32, 24, &palette).unwrap();
    replay.set_font_catalog(catalog).unwrap();
    metafile.play(&mut replay, &mut [0; 768]).unwrap();
    assert_eq!(replay.position(), direct.position());
    assert_eq!(replay.pixels(), direct.pixels());
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn metafile_records_character_geometry_and_pop() {
    use dcpu32_gpi::{
        device::{DeviceOpen, MetafileOpen, NativeDc, NativeDevice, GPIA_ASSOC, OD_METAFILE, PU_PELS},
        logical_font::FontCatalog,
        pmgre::{CHAR_ANGLE_MASK, CHAR_BOX_MASK, CHAR_MODE_MASK, CHAR_SHEAR_MASK},
        AM_NOPRESERVE, AM_PRESERVE, CM_MODE1, CM_MODE2,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1002).unwrap()];
    let catalog = FontCatalog { public: &[], private: &fonts };
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let size = Point::new(64, 48);
    let mut storage = [0; 2048];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: None, size, colors: &[] }).unwrap();
    let initialize = |ps: &mut Gpi<'_>| {
        ps.set_char_mode(CM_MODE2).unwrap();
        ps.set_char_angle(Point::new(0, 1)).unwrap();
        ps.set_char_box(0x68000, 0x90000).unwrap();
    };
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.set_font_catalog(catalog).unwrap();
    initialize(ps);
    dc.open_metafile(&mut MetafileOpen { storage: Some(&mut storage), description: b"" }).unwrap();
    let draw = |ps: &mut Gpi<'_>| {
        ps.char_string_at(Point::new(1, 1), None, b"AB").unwrap();
        assert_eq!(ps.position(), Point::new(1, 14));
        ps.set_attr_mode(AM_PRESERVE).unwrap();
        ps.set_char_direction(dcpu32_gpi::CHDIRN_BOTTOMTOP).unwrap();
        let mut bundle = [0; 40];
        bundle[14..16].copy_from_slice(&(CM_MODE2 as u16).to_le_bytes());
        bundle[20..24].copy_from_slice(&0x90000i32.to_le_bytes());
        bundle[24..28].copy_from_slice(&1i32.to_le_bytes());
        bundle[32..36].copy_from_slice(&2i32.to_le_bytes());
        bundle[36..40].copy_from_slice(&1i32.to_le_bytes());
        ps.set_attrs(2, CHAR_MODE_MASK | CHAR_BOX_MASK | CHAR_ANGLE_MASK | CHAR_SHEAR_MASK, 0, &bundle).unwrap();
        ps.char_string_at(Point::new(20, 1), None, b"AC").unwrap();
        assert_eq!(ps.position(), Point::new(20, 27));
        ps.pop_attributes(4).unwrap();
        assert_eq!(ps.char_direction(), dcpu32_gpi::CHDIRN_BOTTOMTOP);
        ps.pop_attributes(1).unwrap();
        assert_eq!(ps.char_direction(), dcpu32_gpi::CHDIRN_DEFAULT);
        ps.set_attr_mode(AM_NOPRESERVE).unwrap();
        ps.char_string_at(Point::new(36, 1), None, b"BA").unwrap();
        assert_eq!(ps.position(), Point::new(36, 14));
    };
    draw(dc.presentation().unwrap());
    dc.set_metafile_recording(false).unwrap();
    let ps = dc.presentation().unwrap();
    ps.set_char_mode(CM_MODE1).unwrap();
    ps.set_char_box(0, 0).unwrap();
    ps.set_char_angle(Point::new(1, 1)).unwrap();
    ps.set_char_direction(dcpu32_gpi::CHDIRN_RIGHTLEFT).unwrap();
    dc.set_metafile_recording(true).unwrap();
    let last = Point::new(22, 32);
    dc.presentation().unwrap().char_string_at(last, None, b"BC").unwrap();
    let end = dc.presentation().unwrap().position();
    let metafile = dc.close_metafile().unwrap();
    let mut expected = [0; 64 * 48];
    let mut direct = Gpi::new(&mut expected, 64, 48, &palette).unwrap();
    direct.set_font_catalog(catalog).unwrap();
    initialize(&mut direct);
    draw(&mut direct);
    direct.set_char_mode(CM_MODE1).unwrap();
    direct.set_char_direction(dcpu32_gpi::CHDIRN_RIGHTLEFT).unwrap();
    direct.char_string_at(last, None, b"BC").unwrap();
    assert_eq!(end, direct.position());
    let mut actual = [0; 64 * 48];
    let mut replay = Gpi::new(&mut actual, 64, 48, &palette).unwrap();
    replay.set_font_catalog(catalog).unwrap();
    metafile.play(&mut replay, &mut [0; 1024]).unwrap();
    assert_eq!(replay.position(), end);
    assert_eq!(replay.char_mode(), CM_MODE1);
    assert_eq!(replay.char_direction(), dcpu32_gpi::CHDIRN_RIGHTLEFT);
    assert_eq!(replay.char_angle(), Point::new(1, 1));
    assert_eq!(replay.char_box().unwrap(), Point::default());
    assert_eq!(replay.pixels(), direct.pixels());
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn metafile_records_text_and_redefined_logical_fonts() {
    check_metafile_font_redefinition(false);
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn metafile_records_font_redefinition_after_resetting_ps() {
    check_metafile_font_redefinition(true);
}

fn check_metafile_font_redefinition(reset: bool) {
    use dcpu32_gpi::{
        device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, GRES_ALL, OD_METAFILE, PU_PELS},
        font::{CHS_LEAVEPOS, CHS_VECTOR},
        logical_font::{FontAttrs, FontCatalog},
        metafile::PlayMetafile,
        segments::SegmentStore,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [1002, 1005].map(|id| ImageFont::from_module(&bytes, id).unwrap());
    let catalog = FontCatalog { public: &[], private: &fonts };
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let size = Point::new(32, 24);
    let first = Point::new(1, 1);
    let second = Point::new(1, 12);
    let mut storage = [0; 1536];
    let device = NativeDc::default();
    let mut slot = None;
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    dc.open(OD_METAFILE, &mut DeviceOpen { pixels: Some(&mut storage), size, colors: &[] }).unwrap();
    let ps = dc.create(size, GPIA_ASSOC | PU_PELS).unwrap();
    ps.set_font_catalog(catalog).unwrap();
    let draw = |ps: &mut Gpi<'_>| {
        ps.create_log_font(197, Some(*b"COURIER "), &FontAttrs { match_id: 1, ..FontAttrs::default() }).unwrap();
        if reset {
            ps.set_attr_mode(dcpu32_gpi::AM_PRESERVE).unwrap();
        }
        ps.set_char_set(197).unwrap();
        if reset {
            ps.set_marker_set(197).unwrap();
        }
        ps.char_string_at(first, None, b"AB").unwrap();
        assert!(ps.position().x > first.x);
        if reset {
            ps.reset_ps(&mut SegmentStore::new(), GRES_ALL).unwrap();
        } else {
            ps.set_char_set(0).unwrap();
            ps.delete_set_id(197).unwrap();
        }
        ps.create_log_font(197, Some(*b"OTHER   "), &FontAttrs { match_id: 2, ..FontAttrs::default() }).unwrap();
        ps.set_char_set(197).unwrap();
        ps.char_string_pos_at(second, None, b"AC", CHS_VECTOR | CHS_LEAVEPOS, None, &[11, 12]).unwrap();
        assert_eq!(ps.position(), second);
    };
    draw(ps);
    let metafile = dc.close_metafile().unwrap();
    let mut mapped = metafile.mapped_fonts().unwrap();
    assert_eq!(mapped.read().unwrap().unwrap().local_id, 0);
    let first_font = mapped.read().unwrap().unwrap();
    assert_eq!((first_font.local_id, first_font.name), (197, *b"COURIER "));
    assert!(mapped.read().unwrap().is_none());
    let wire = metafile.bytes();
    let delete = [0xfe, 0xd5, 0, 6, 3, 0, 197, 0, 0, 0];
    let create = [0xfe, 0xd5, 0, 72, 2, 0, b'O', b'T', b'H', b'E', b'R', b' ', b' ', b' ', 197, 0, 0, 0];
    let delete_at = wire.windows(delete.len()).position(|bytes| bytes == delete).unwrap();
    let create_at = wire.windows(create.len()).position(|bytes| bytes == create).unwrap();
    assert!(delete_at < create_at);
    let mut expected = [0; 32 * 24];
    let mut direct = Gpi::new(&mut expected, 32, 24, &palette).unwrap();
    direct.set_font_catalog(catalog).unwrap();
    draw(&mut direct);
    let mut actual = [0; 32 * 24];
    let mut replay = Gpi::new(&mut actual, 32, 24, &palette).unwrap();
    replay.set_font_catalog(catalog).unwrap();
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 3], renumbered_segments: None, description: &mut [], scratch: &mut [0; 512],
    };
    metafile.play_with_options(&mut replay, &mut SegmentStore::new(), &mut request).unwrap();
    assert_eq!(replay.position(), second);
    assert_eq!(replay.char_set(), 197);
    assert_eq!(replay.current_font().unwrap().face(), fonts[1].face());
    assert!(direct.pixels().iter().any(|&pixel| pixel != 0));
    assert_eq!(replay.pixels(), direct.pixels());
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn metafile_code_page_controls_the_recorded_text() {
    use dcpu32_gpi::{logical_font::FontCatalog, metafile::{Metafile, PlayMetafile}, segments::SegmentStore};

    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1002).unwrap()];
    let catalog = FontCatalog { public: &[], private: &fonts };
    let palette = [Rgb::BLACK, Rgb::WHITE];
    let mut wire = [
        0, 8, 0xd3, 0xa8, 0xa8, 0, 0, 0,
        0, 8, 0xd3, 0xa8, 0xbb, 0, 0, 0,
        0, 21, 0xd3, 0xee, 0xbb, 0, 0, 0,
        0xfe, 0xd5, 0, 6, 8, 0, 0xf4, 1, 0, 0, 0xb1, 1, 0xc1,
        0, 8, 0xd3, 0xa9, 0xbb, 0, 0, 0,
        0, 8, 0xd3, 0xa9, 0xa8, 0, 0, 0,
    ];
    let mut metafile = Metafile::load(&mut wire).unwrap();
    let start = Point::new(1, 2);
    let mut actual = [0; 192];
    let mut replay = Gpi::new(&mut actual, 16, 12, &palette).unwrap();
    replay.set_font_catalog(catalog).unwrap();
    replay.set_position(start).unwrap();
    metafile.play(&mut replay, &mut [0; 32]).unwrap();
    assert_eq!(replay.query_cp(), 850);

    let mut expected = [0; 192];
    let mut direct = Gpi::new(&mut expected, 16, 12, &palette).unwrap();
    direct.set_font_catalog(catalog).unwrap();
    direct.char_string_at(start, None, &[0xc1]).unwrap();
    assert_eq!(replay.pixels(), direct.pixels());

    let mut segments = SegmentStore::new();
    let mut request = PlayMetafile {
        printer: None, options: &[0, 0, 0, 3], renumbered_segments: None, description: &mut [], scratch: &mut [0; 32],
    };
    replay.erase();
    replay.set_position(start).unwrap();
    metafile.play_with_options(&mut replay, &mut segments, &mut request).unwrap();
    assert_eq!(replay.query_cp(), 500);
    assert_ne!(replay.pixels(), direct.pixels());
    direct.erase();
    direct.char_string_at(start, None, b"A").unwrap();
    assert_eq!(replay.pixels(), direct.pixels());

    metafile.set_bits(24 + 8, &[1]).unwrap();
    replay.set_cp(437).unwrap();
    assert!(metafile.play_with_options(&mut replay, &mut segments, &mut request).is_err());
    assert_eq!(replay.query_cp(), 437);
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn courier_and_proportional_faces_from_disk_three() {
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1002).unwrap();
    assert_eq!(font.face(), b"Courier");
    let glyph = font.glyph(65);
    assert_eq!((glyph.width, glyph.height), (7, 10));
    assert!(glyph.pixel(3, 2));
    assert!(!glyph.pixel(0, 2));
    for id in 1002..=1015 {
        ImageFont::from_module(&bytes, id).unwrap();
    }
    let mut pixels = [0; 16 * 10];
    let mut ps = Gpi::new(&mut pixels, 16, 10, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.char_string_at(Point::new(0, 1), &font, b"AB").unwrap();
    assert_eq!(ps.position(), Point::new(16, 1));
    assert!(ps.pixels()[2 * 16 + 3] != 0);
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn foca_outline_font_draws_with_os2_character_metrics() {
    use dcpu32_gpi::logical_font::{FontAttrs, FontMatch};

    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [1002, 1016, 1017, 1018].map(|id| ImageFont::from_module(&bytes, id).unwrap());
    assert!(fonts[1..].iter().all(ImageFont::is_outline));
    let mut pixels = [0; 72 * 64];
    let mut ps = Gpi::new(&mut pixels, 72, 64, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.load_private_fonts(&fonts).unwrap();
    assert!(matches!(
        ps.create_log_font(1, Some(*b"FONTTEST"), &FontAttrs {
            face: b"Courier",
            code_page: 850,
            font_use: 4,
            ..FontAttrs::default()
        }),
        Ok(FontMatch::Exact)
    ));
    ps.set_char_set(1).unwrap();
    ps.set_char_mode(dcpu32_gpi::CM_MODE3).unwrap();
    let start = Point::new(4, 8);
    for (size, width, top, bottom) in [(12, 24, 16, -6), (32, 64, 44, -17)] {
        ps.set_char_box(size << 16, size << 16).unwrap();
        let mut bounds = [Point::default(); 5];
        ps.query_text_box(None, b"AO", &mut bounds).unwrap();
        assert_eq!(bounds, [
            Point::new(0, top), Point::new(0, bottom),
            Point::new(width, top), Point::new(width, bottom), Point::new(width, 0),
        ]);
        ps.erase();
        ps.char_string_at(start, None, b"AO").unwrap();
        assert_eq!(ps.position(), Point::new(start.x + width, start.y));
        assert!(ps.pixels().iter().any(|&pixel| pixel != 0));
    }
    // At 32 pels the serif and crossbar are ink, and the counter above them is empty.
    for (point, color) in [
        (Point::new(8, 8), Rgb::WHITE),
        (Point::new(18, 19), Rgb::WHITE),
        (Point::new(21, 30), Rgb::BLACK),
        (Point::new(52, 23), Rgb::BLACK),
    ] {
        assert_eq!(ps.pel_at(point), Ok(color), "{point:?}");
    }
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn foca_writing_directions_match_original_os2_positions_and_text_boxes() {
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1016).unwrap();
    let mut surface = [0; 96 * 96];
    let mut ps = Gpi::new(&mut surface, 96, 96, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_char_mode(dcpu32_gpi::CM_MODE3).unwrap();
    ps.set_char_box(12 << 16, 12 << 16).unwrap();
    let start = Point::new(30, 30);
    let mut origins = [Point::default(); 3];
    let mut bounds = [Point::default(); 5];
    let cases = [
        (0, (42, 30), (54, 30), [(0, 16), (0, -6), (24, 16), (24, -6), (24, 0)]),
        (1, (42, 30), (54, 30), [(0, 16), (0, -6), (24, 16), (24, -6), (24, 0)]),
        (2, (30, 7), (30, -15), [(0, 0), (0, -52), (12, 0), (12, -52), (12, 0)]),
        (3, (18, 30), (6, 30), [(-24, 16), (-24, -6), (0, 16), (0, -6), (-24, 0)]),
        (4, (30, 53), (30, 75), [(0, 45), (0, -6), (12, 45), (12, -6), (12, 0)]),
    ];
    for (direction, second, end, expected_bounds) in cases {
        let end = Point::new(end.0, end.1);
        ps.set_char_direction(direction).unwrap();
        ps.query_char_string_pos_at(start, &font, b"AO", None, &mut origins).unwrap();
        assert_eq!(origins, [start, Point::new(second.0, second.1), end]);
        ps.query_text_box(&font, b"AO", &mut bounds).unwrap();
        assert_eq!(bounds, expected_bounds.map(|(x, y)| Point::new(x, y)));
        ps.erase();
        ps.char_string_at(start, &font, b"AO").unwrap();
        assert_eq!(ps.position(), end);
    }

    let raster = |ps: &mut Gpi<'_>, direction, origin| {
        ps.erase();
        ps.set_char_direction(direction).unwrap();
        ps.char_string_at(origin, &font, b"A").unwrap();
        ps.pixels().to_vec()
    };
    for (direction, origin) in [(2, Point::new(30, 7)), (3, Point::new(18, 30)), (4, start)] {
        let actual = raster(&mut ps, direction, start);
        assert!(actual.iter().any(|&pel| pel != 0));
        assert_eq!(actual, raster(&mut ps, 1, origin), "direction {direction}");
    }

    ps.set_char_angle(Point::new(0, 1)).unwrap();
    let rotated = [
        (2, (75, 30), [(0, 0), (52, 0), (0, 12), (52, 12), (0, 12)]),
        (3, (30, 6), [(-16, -24), (6, -24), (-16, 0), (6, 0), (0, -24)]),
        (4, (-15, 30), [(-45, 0), (6, 0), (-45, 12), (6, 12), (0, 12)]),
    ];
    for (direction, (x, y), expected_bounds) in rotated {
        ps.set_char_direction(direction).unwrap();
        ps.char_string_at(start, &font, b"AO").unwrap();
        assert_eq!(ps.position(), Point::new(x, y));
        ps.query_text_box(&font, b"AO", &mut bounds).unwrap();
        assert_eq!(bounds, expected_bounds.map(|(x, y)| Point::new(x, y)));
    }
    ps.set_char_direction(2).unwrap();
    ps.set_char_angle(Point::new(1, 0)).unwrap();
    for (width, height, end_y, bottom) in [(8, 8, 0, -34), (20, 8, 0, -34), (8, 20, -46, -86)] {
        ps.set_char_box(width << 16, height << 16).unwrap();
        ps.char_string_at(start, &font, b"AO").unwrap();
        assert_eq!(ps.position(), Point::new(30, end_y));
        ps.query_text_box(&font, b"AO", &mut bounds).unwrap();
        assert_eq!(bounds[3], Point::new(width, bottom));
    }
    ps.set_char_box(12 << 16, 12 << 16).unwrap();
    let increments = [710, 1420];
    for (direction, second, end) in [
        (1, (42, 30), (66, 30)),
        (2, (30, 7), (30, -15)),
        (3, (18, 30), (-6, 30)),
        (4, (30, 53), (30, 75)),
    ] {
        ps.set_char_direction(direction).unwrap();
        ps.query_char_string_pos_at(start, &font, b"AO", Some(&increments), &mut origins).unwrap();
        assert_eq!(origins, [start, Point::new(second.0, second.1), Point::new(end.0, end.1)]);
        ps.char_string_pos_at(start, &font, b"AO", dcpu32_gpi::font::CHS_VECTOR, None, &increments).unwrap();
        assert_eq!(ps.position(), Point::new(66, 30));
    }

    let raster = ImageFont::from_module(&bytes, 1002).unwrap();
    ps.set_char_mode(dcpu32_gpi::CM_MODE1).unwrap();
    for (direction, end_y, top, bottom) in [(2, 10, 0, -21), (4, 50, 20, -1)] {
        ps.set_char_direction(direction).unwrap();
        ps.char_string_at(start, &raster, b"AO").unwrap();
        assert_eq!(ps.position(), Point::new(30, end_y));
        ps.query_text_box(&raster, b"AO", &mut bounds).unwrap();
        assert_eq!(bounds, [
            Point::new(0, top), Point::new(0, bottom), Point::new(8, top),
            Point::new(8, bottom), Point::new(0, end_y - start.y),
        ]);
    }

    use dcpu32_gpi::device::{NativeDc, NativeDevice, GPIF_LONG, PU_PELS};
    let mut slot = None;
    let device = NativeDc::default();
    let mut dc = NativeDevice::unopened(&device, &mut slot).unwrap();
    let ps = dc.create(Point::new(1_000_000, 1_000_000), GPIF_LONG | PU_PELS).unwrap();
    ps.set_page_viewport(dcpu32_gpi::Rect::new(0, 0, 10, 10)).unwrap();
    ps.set_char_mode(dcpu32_gpi::CM_MODE2).unwrap();
    assert!(ps.char_box().is_err());
    ps.query_char_string_pos_at(start, &raster, b"AO", Some(&[5, 7]), &mut origins).unwrap();
    assert_eq!(origins, [start, Point::new(35, 30), Point::new(42, 30)]);
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn foca_courier_straight_outline_matches_the_os2_ega_mask() {
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1016).unwrap();
    let mut pixels = [0; 64 * 64];
    let mut ps = Gpi::new(&mut pixels, 64, 64, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_char_mode(dcpu32_gpi::CM_MODE3).unwrap();
    // FNV-1a of the foreground mask read with GpiQueryPel on OS/2 4.99 EGA.
    for (size, count, expected) in [
        (12, 73, 0x5b25_92f6_01ab_2b76),
        (16, 105, 0x3604_2871_be57_5752),
        (24, 194, 0x299a_c46f_b4f3_f983),
        (32, 319, 0x16dc_3d6e_a8e5_17c8),
    ] {
        ps.erase();
        ps.set_char_box(size << 16, size << 16).unwrap();
        ps.char_string_at(Point::new(4, 8), &font, b"A").unwrap();
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for y in 6..44 {
            for x in 2..38 {
                let ink = u64::from(ps.pel_at(Point::new(x, y)).unwrap() == Rgb::WHITE);
                hash = (hash ^ ink).wrapping_mul(0x100_0000_01b3);
            }
        }
        assert_eq!(ps.pixels().iter().filter(|&&pixel| pixel != 0).count(), count, "{size}");
        assert_eq!(hash, expected, "{size}");
    }
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn foca_courier_conics_match_original_os2_and_large_glyph_can_retry() {
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1016).unwrap();
    let mut surface = [0; 64 * 64];
    let mut ps = Gpi::new(&mut surface, 64, 64, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_char_mode(dcpu32_gpi::CM_MODE3).unwrap();
    let origin = Point::new(10, 18);
    // Exact 56 × 56 pel captures from OS/2 4.99 EGA.
    for (glyph, size, expected) in [
        (b"A", 8, 0xe11b_c5f7_303f_008a),
        (b"O", 8, 0x16c4_b237_28f2_8d4d),
        (b"O", 12, 0x8f62_bd1d_93c6_33c4),
        (b"O", 16, 0xf52b_bef0_f63e_474d),
        (b"O", 20, 0x9f68_a412_9288_0da5),
        (b"O", 24, 0x50e8_0603_b7b3_e87d),
        (b"O", 28, 0x93ef_4ecd_7036_23a4),
        (b"O", 32, 0x94b4_f358_d064_b944),
        (b"S", 12, 0x1012_65b2_ff27_d91f),
        (b"S", 24, 0xe8ad_f803_be32_edb3),
        (b"S", 28, 0x38bf_c5fb_d79e_0ac5),
        (b"S", 32, 0x5cda_f4d9_d5a9_49d2),
        (b"g", 8, 0x4d82_02e9_fb58_e0a4),
        (b"g", 12, 0x6cad_d826_9675_95df),
        (b"g", 24, 0xd782_f6ec_3256_1b7b),
        (b"g", 32, 0x4c2e_c624_b544_e8e9),
    ] {
        ps.erase();
        ps.set_char_box(size << 16, size << 16).unwrap();
        ps.char_string_at(origin, &font, glyph).unwrap();
        assert_eq!(ps.position(), Point::new(origin.x + size, origin.y));
        assert_eq!(outline_mask_hash(&ps), expected, "{glyph:?} at {size} pels");
    }

    ps.erase();
    ps.set_char_box(96 << 16, 96 << 16).unwrap();
    ps.char_string_at(origin, &font, b"O").unwrap();
    assert_eq!(ps.position(), Point::new(106, 18));
    assert!(ps.pixels().iter().any(|&pixel| pixel != 0));
}

fn outline_mask_hash(ps: &Gpi<'_>) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for y in 4..60 {
        for x in 4..60 {
            let ink = u64::from(ps.pel_at(Point::new(x, y)).unwrap() == Rgb::WHITE);
            hash = (hash ^ ink).wrapping_mul(0x100_0000_01b3);
        }
    }
    hash
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn ega_font_patterns_use_eight_device_pels_and_reject_outline_sets() {
    use dcpu32_gpi::{
        bitmap::BitmapInfo, device::PU_PELS, logical_font::FontAttrs,
        segments::{DrawMode, SegmentStore}, BoxStyle, GpiError, AM_PRESERVE,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [1002, 1016].map(|id| ImageFont::from_module(&bytes, id).unwrap());
    let colors = [Rgb::BLACK, Rgb::WHITE];
    let mut surface = [0; 16 * 16];
    let mut raster = [0; 8 * 16];
    let mut palette = [Rgb::BLACK; 16];
    let mut store = SegmentStore::new();
    let mut ps = Gpi::new_memory(&mut surface, 16, 16, &colors).unwrap();
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 16, height: 16, bits: 4 }, None, &mut raster, &mut palette,
    ).unwrap());
    ps.set_ps(&mut store, Point::default(), PU_PELS).unwrap();
    ps.set_bitmap(&mut bitmap).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.load_private_fonts(&fonts).unwrap();
    for (id, font_use) in [(1, 0), (2, 4)] {
        ps.create_log_font(id, None, &FontAttrs {
            face: b"Courier", code_page: 850, font_use, ..FontAttrs::default()
        }).unwrap();
    }
    ps.set_pattern_set(1).unwrap();
    ps.set_pattern(b'A').unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    assert_eq!(ps.set_pattern_set(2), Err(GpiError::UNSUPPORTED));
    assert_eq!(ps.pattern_set(), 1);
    assert_eq!(ps.pop_attributes(1), Err(GpiError::INVALID_PARAMETER));
    store.set_draw_mode(DrawMode::Retain).unwrap();
    store.open(1).unwrap();
    store.set_pattern_set(&mut ps, 2).unwrap();
    assert_eq!(store.element_pointer(), 1);
    assert_eq!(ps.pattern_set(), 1);
    store.close().unwrap();
    store.set_draw_mode(DrawMode::Draw).unwrap();
    assert_eq!(store.draw_segment(1, &mut ps), Err(GpiError::UNSUPPORTED));
    ps.draw_box(Point::new(16, 16), BoxStyle::Fill).unwrap();
    // Courier A in the lower-left eight rows, read in ascending device Y.
    let rows = [0, 0xee, 0x44, 0x7c, 0x28, 0x28, 0x10, 0x70];
    for y in 0..16 {
        for x in 0..16 {
            let ink = rows[(y % 8) as usize] & (0x80 >> (x % 8)) != 0;
            let expected = if ink { Rgb::WHITE } else { Rgb::BLACK };
            assert_eq!(ps.pel_at(Point::new(x, y)), Ok(expected), "{x},{y}");
        }
    }
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn foca_outline_markers_match_original_os2() {
    use dcpu32_gpi::{
        bitmap::BitmapInfo, device::PU_PELS, logical_font::FontAttrs,
        segments::{SegmentAttr, SegmentStore}, transform::MatrixMode,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1016).unwrap()];
    let red = Rgb::new(255, 0, 0);
    let cyan = Rgb::new(0, 255, 255);
    let colors = [Rgb::BLACK, Rgb::WHITE, red, cyan];
    let mut surface = [0; 64 * 64];
    let mut raster = [0; 32 * 64];
    let mut palette = [Rgb::BLACK; 16];
    let mut segments = SegmentStore::new();
    let mut ps = Gpi::new_memory(&mut surface, 64, 64, &colors).unwrap();
    let mut physical = [Rgb::BLACK; 16];
    physical[..colors.len()].copy_from_slice(&colors);
    let mut bitmap = Some(ps.create_bitmap(
        BitmapInfo { width: 64, height: 64, bits: 4 },
        Some((&[0; 32 * 64], &physical)), &mut raster, &mut palette,
    ).unwrap());
    ps.set_ps(&mut segments, Point::default(), PU_PELS).unwrap();
    ps.set_bitmap(&mut bitmap).unwrap();
    ps.set_foreground(-2).unwrap();
    ps.load_private_fonts(&fonts).unwrap();
    ps.create_log_font(1, None, &FontAttrs {
        face: b"Courier", code_page: 850, font_use: 4, ..FontAttrs::default()
    }).unwrap();
    ps.set_marker_set(1).unwrap();
    let center = Point::new(24, 26);
    let capital_a = 0xbe51_f3ce_0a5b_24e6;
    for (symbol, width, height, expected) in [
        (b'A', 12 << 16, 12 << 16, capital_a),
        (b'A', 20 << 16, 8 << 16, 0x7b47_e424_d04e_2217),
        (b'g', 12 << 16, 12 << 16, 0xec14_3254_0165_465f),
        (b'A', 11 << 16, 9 << 16, 0x9624_2c16_b7e9_83c5),
        (b'A', (11 << 16) + 32768, (9 << 16) + 32768, 0x24d5_e4b1_b62d_2de2),
    ] {
        ps.erase();
        ps.set_marker(symbol).unwrap();
        ps.set_marker_box(width, height).unwrap();
        ps.marker(center).unwrap();
        assert_eq!(ps.position(), center);
        assert_eq!(outline_mask_hash(&ps), expected, "{symbol} at {width}×{height}");
    }

    ps.erase();
    ps.set_marker_box(12 << 16, 12 << 16).unwrap();
    ps.set_model_transform(&[0, 65536, 0, -65536, 0, 0, 48, 0, 1], MatrixMode::Replace).unwrap();
    ps.marker(center).unwrap();
    ps.set_model_transform(&[], MatrixMode::Replace).unwrap();
    let rotated: Vec<_> = (0..64).flat_map(|y| (0..64).map(move |x| (x, y)))
        .filter(|&(x, y)| ps.pel_at(Point::new(x, y)) == Ok(Rgb::WHITE)).collect();
    assert_eq!(rotated.iter().map(|&(x, _)| x).min(), Some(15));
    assert_eq!(rotated.iter().map(|&(x, _)| x).max(), Some(27));
    assert_eq!(rotated.first().map(|&(_, y)| y), Some(18));
    assert_eq!(rotated.last().map(|&(_, y)| y), Some(30));

    ps.erase();
    ps.set_rgb_mode(true);
    ps.set_background(red.to_u32() as i32).unwrap();
    ps.set_back_mix(2);
    ps.marker(center).unwrap();
    assert_eq!(outline_mask_hash(&ps), capital_a);
    let mut background_hash = 0xcbf2_9ce4_8422_2325u64;
    for y in 4..60 {
        for x in 4..60 {
            let pel = ps.pel_at(Point::new(x, y)).unwrap();
            let background = u64::from(pel == red);
            background_hash = (background_hash ^ background).wrapping_mul(0x100_0000_01b3);
        }
    }
    assert_eq!(background_hash, 0xba68_7c96_500b_dedf);

    ps.erase();
    ps.set_mix(dcpu32_gpi::MixMode::Xor).unwrap();
    ps.marker(center).unwrap();
    let mut xor_hash = 0xcbf2_9ce4_8422_2325u64;
    for y in 4..60 {
        for x in 4..60 {
            let ink = u64::from(ps.pel_at(Point::new(x, y)).unwrap() == cyan);
            xor_hash = (xor_hash ^ ink).wrapping_mul(0x100_0000_01b3);
        }
    }
    assert_eq!(xor_hash, capital_a);

    ps.erase();
    ps.set_mix(dcpu32_gpi::MixMode::Overwrite).unwrap();
    ps.set_back_mix(5);
    ps.set_marker_set(0).unwrap();
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    segments.open(1).unwrap();
    segments.set_marker_set(&mut ps, 1).unwrap();
    segments.set_marker_box(&mut ps, Point::new(12 << 16, 12 << 16)).unwrap();
    segments.set_marker_symbol(&mut ps, b'A').unwrap();
    segments.marker(&mut ps, center).unwrap();
    segments.close().unwrap();
    segments.draw_segment(1, &mut ps).unwrap();
    assert_eq!(outline_mask_hash(&ps), capital_a);
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn foca_transformed_outlines_match_original_os2() {
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let [courier, helvetica] = [1016, 1018].map(|id| ImageFont::from_module(&bytes, id).unwrap());
    let mut surface = [0; 64 * 64];
    let mut ps = Gpi::new(&mut surface, 64, 64, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_char_mode(dcpu32_gpi::CM_MODE3).unwrap();
    // Exact 56 × 56 pel captures from OS/2 4.99 EGA.
    for (font, glyph, (width, height), angle, shear, expected) in [
        (&courier, b"O", (12, 20), (1, 0), (1, 8), 0x8cf9_c3fc_49ce_4fd3),
        (&courier, b"O", (18, 24), (1, 1), (1, 4), 0x0b03_45ff_5239_b8f1),
        (&courier, b"S", (20, 14), (1, 0), (-1, 4), 0x4616_d30e_aace_5a68),
        (&courier, b"S", (8, 8), (1, 1), (0, 1), 0x84e7_3625_d47c_6f65),
        (&courier, b"S", (24, 24), (0, 1), (0, 1), 0xb2b3_ac2b_9126_1e33),
        (&helvetica, b"O", (16, 24), (1, 0), (1, 6), 0xd9b0_35e8_923e_b75d),
        (&helvetica, b"g", (18, 20), (0, 1), (-1, 6), 0xb4df_fcfe_97b8_077a),
    ] {
        ps.erase();
        ps.set_char_box(width << 16, height << 16).unwrap();
        ps.set_char_angle(Point::new(angle.0, angle.1)).unwrap();
        ps.set_char_shear(Point::new(shear.0, shear.1)).unwrap();
        ps.char_string_at(Point::new(30, 25), font, glyph).unwrap();
        assert_eq!(outline_mask_hash(&ps), expected);
    }
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn foca_sans_uses_its_compact_outline_directory() {
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1019).unwrap()];
    assert_eq!(fonts[0].face(), b"SANS");
    let mut pixels = [0; 72 * 64];
    let mut ps = Gpi::new(&mut pixels, 72, 64, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.load_private_fonts(&fonts).unwrap();
    ps.set_char_box(32 << 16, 32 << 16).unwrap();
    ps.set_char_mode(dcpu32_gpi::CM_MODE3).unwrap();
    let mut widths = [0; 16];
    ps.current_width_table(65, &mut widths).unwrap();
    assert_eq!(widths, [27, 27, 30, 30, 27, 25, 32, 30, 11, 20, 27, 23, 34, 30, 32, 27]);
    let mut bounds = [Point::default(); 5];
    ps.query_text_box(None, b"AO", &mut bounds).unwrap();
    assert_eq!(bounds, [
        Point::new(0, 43), Point::new(0, -13), Point::new(59, 43),
        Point::new(59, -13), Point::new(59, 0),
    ]);
    let start = Point::new(4, 8);
    ps.char_string_at(start, None, b"AO").unwrap();
    assert_eq!(ps.position(), Point::new(63, 8));
    assert!(ps.pixels().iter().any(|&pixel| pixel != 0));
    ps.erase();
    ps.set_cp(437).unwrap();
    ps.char_string_at(start, None, &[0xfc]).unwrap();
    assert_eq!(ps.position(), Point::new(15, 8));
    assert!(ps.pixels().iter().all(|&pixel| pixel == 0));
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn outline_width_table_uses_the_current_box_width() {
    use dcpu32_gpi::logical_font::FontAttrs;

    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [1016, 1018].map(|id| ImageFont::from_module(&bytes, id).unwrap());
    let mut pixel = [0];
    let mut ps = Gpi::new(&mut pixel, 1, 1, &[Rgb::BLACK]).unwrap();
    ps.load_private_fonts(&fonts).unwrap();
    for (id, face) in [(1, b"Courier".as_slice()), (2, b"Helvetica".as_slice())] {
        ps.create_log_font(id, None, &FontAttrs {
            face, font_use: 4, ..FontAttrs::default()
        }).unwrap();
    }

    let mut widths = [0; 16];
    for (width, height, helvetica) in [
        (32, 32, [26, 26, 28, 28, 26, 23, 30, 28, 11, 19, 26, 21, 32, 28, 30, 26]),
        (12, 20, [10, 10, 10, 10, 10, 9, 11, 10, 4, 7, 10, 8, 12, 10, 11, 10]),
    ] {
        ps.set_char_box(width << 16, height << 16).unwrap();
        ps.set_char_set(1).unwrap();
        ps.current_width_table(65, &mut widths).unwrap();
        assert_eq!(widths, [width; 16]);
        ps.set_char_set(2).unwrap();
        ps.current_width_table(65, &mut widths).unwrap();
        assert_eq!(widths, helvetica);
    }
    ps.set_char_set(1).unwrap();
    ps.set_char_angle(Point::new(0, 1)).unwrap();
    for (width, result) in [(819_339, 12), (819_340, 13), (-819_339, -12), (-819_340, -13)] {
        ps.set_char_box(width, 20 << 16).unwrap();
        ps.current_width_table(65, &mut widths).unwrap();
        assert_eq!(widths, [result; 16]);
    }
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn text_measurement_and_vector_output_share_the_raster_font_advances() {
    use dcpu32_gpi::{
        font::{CHS_CLIP, CHS_LEAVEPOS, CHS_OPAQUE, CHS_VECTOR},
        Rect,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1002).unwrap();
    let mut pixels = [0; 32 * 16];
    let mut ps = Gpi::new(&mut pixels, 32, 16, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let start = Point::new(4, 4);
    ps.set_position(start).unwrap();
    let mut widths = [0; 2];
    font.query_width_table(65, &mut widths).unwrap();
    assert_eq!(widths, [8, 8]);
    let mut bounds = [Point::default(); 5];
    ps.query_text_box(&font, b"AB", &mut bounds).unwrap();
    assert_eq!(
        bounds,
        [
            Point::new(0, 9),
            Point::new(0, -1),
            Point::new(16, 9),
            Point::new(16, -1),
            Point::new(16, 0)
        ]
    );
    let mut pos = [Point::default(); 2];
    ps.query_char_string_pos(&font, b"AB", Some(&[11, -2]), &mut pos)
        .unwrap();
    assert_eq!(pos, [start, Point::new(15, 4)]);
    assert_eq!(ps.position(), start);
    ps.char_string_pos(&font, b"AB", CHS_VECTOR, None, &[11, -2])
        .unwrap();
    assert_eq!(ps.position(), Point::new(13, 4));
    let before = ps.pixels().to_vec();
    ps.char_string_pos_at(
        start,
        &font,
        b"AB",
        CHS_VECTOR | CHS_CLIP | CHS_OPAQUE | CHS_LEAVEPOS,
        Some(Rect::new(4, 3, 14, 13)),
        &[20, 0],
    )
    .unwrap();
    assert_eq!(ps.position(), start);
    assert_eq!(ps.pixels(), before);
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn text_boundary_measures_glyph_and_background_output_in_model_space() {
    use dcpu32_gpi::{
        font::{CHS_CLIP, CHS_LEAVEPOS, CHS_OPAQUE},
        pmgre::set_mix_attribute, segments::SegmentStore, transform::MatrixMode,
        MixMode, Rect, DCTL_BOUNDARY, DCTL_DISPLAY,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1002).unwrap();
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let segments = SegmentStore::new();
    ps.set_draw_control(&segments, DCTL_BOUNDARY, 1).unwrap();
    ps.set_draw_control(&segments, DCTL_DISPLAY, 0).unwrap();
    let one = 1 << 16;
    ps.set_model_transform(&[0, one, 0, -one, 0, 0, 20, 30], MatrixMode::Replace).unwrap();
    ps.set_viewing_transform(&[0, 0, 0, 0, 0], MatrixMode::Replace).unwrap();
    let start = Point::new(0, 1);
    let foreground = Rect::new(3, 7, 4, 8);
    let flags = CHS_CLIP | CHS_LEAVEPOS;

    ps.char_string_pos_at(start, &font, b"A", flags, Some(foreground), &[]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(13, 33, 13, 33)));
    assert_eq!(ps.position(), start);

    ps.reset_boundary_data().unwrap();
    ps.char_string_at(start, &font, b" ").unwrap();
    let empty = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    assert_eq!(ps.query_boundary_data(), Ok(empty));
    ps.set_mix(MixMode::Leave).unwrap();
    ps.char_string_pos_at(start, &font, b"A", flags, Some(foreground), &[]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(empty));

    set_mix_attribute(&mut ps, 4, 2, 0).unwrap();
    let background = Rect::new(0, 7, 1, 8);
    ps.char_string_pos_at(start, &font, b"A", flags, Some(background), &[]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(13, 30, 13, 30)));

    ps.reset_boundary_data().unwrap();
    let opaque = Rect::new(4, 3, 14, 13);
    ps.char_string_pos_at(start, &font, b"", CHS_OPAQUE, Some(opaque), &[]).unwrap();
    assert_eq!(ps.query_boundary_data(), Ok(Rect::new(7, 34, 17, 44)));
    assert_eq!(ps.pixels(), &[0; 9]);
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn foca_metrics_expand_to_pm_words_and_longs() {
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1002).unwrap();
    let mut metrics = [0; 208];
    font.query_font_metrics(&mut metrics).unwrap();
    assert_eq!(&metrics[32..39], b"Courier");
    assert_eq!(i32::from_le_bytes(metrics[100..104].try_into().unwrap()), 5);
    assert_eq!(&metrics[204..], &1002u32.to_le_bytes());
    assert!(font.query_kerning_pairs(&mut []).is_ok());
}

#[test]
fn signed_kerning_and_proportional_advances_from_font_records() {
    use dcpu32_gpi::font::KerningPair;
    // Two ABC records plus the terminating record, one raster pel per glyph.
    let mut definition = vec![0u8; 20 + 168 + 28 + 30 + 2];
    let word = |b: &mut [u8], i: usize, v: u16| b[i..i + 2].copy_from_slice(&v.to_le_bytes());
    let long = |b: &mut [u8], i: usize, v: u32| b[i..i + 4].copy_from_slice(&v.to_le_bytes());
    long(&mut definition, 0, 0xfffffffe);
    long(&mut definition, 4, 20);
    definition[8..17].copy_from_slice(b"OS/2 FONT");
    long(&mut definition, 20, 1);
    long(&mut definition, 24, 168);
    word(&mut definition, 20 + 114, 65);
    word(&mut definition, 20 + 116, 1);
    word(&mut definition, 20 + 160, 1);
    let h = 188;
    long(&mut definition, h, 2);
    long(&mut definition, h + 4, 60);
    word(&mut definition, h + 10, 0xb8);
    word(&mut definition, h + 12, 10);
    word(&mut definition, h + 16, 1);
    word(&mut definition, h + 26, 1);
    for (i, (a, c)) in [(-1i16, 3u16), (2, 4)].into_iter().enumerate() {
        let cell = h + 28 + i * 10;
        long(&mut definition, cell, (h + 58 + i) as u32);
        word(&mut definition, cell + 4, a as u16);
        word(&mut definition, cell + 6, 1);
        word(&mut definition, cell + 8, c);
        definition[h + 58 + i] = 0x80;
    }
    definition.extend(3u32.to_le_bytes());
    definition.extend(14u32.to_le_bytes());
    definition.extend(65u16.to_le_bytes());
    definition.extend(86u16.to_le_bytes());
    definition.extend((-2i16).to_le_bytes());
    definition.extend([255, 255, 255, 255, 8, 0, 0, 0]);
    let font = ImageFont::parse(&definition).unwrap();
    let mut widths = [0; 2];
    font.query_width_table(65, &mut widths).unwrap();
    assert_eq!(widths, [3, 7]);
    let mut pixels = [0; 16];
    let mut ps = Gpi::new(&mut pixels, 16, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut bounds = [Point::default(); 5];
    ps.query_text_box(&font, b"AB", &mut bounds).unwrap();
    assert_eq!(bounds[0], Point::new(-1, 1));
    assert_eq!(bounds[4], Point::new(10, 0));
    ps.char_string_at(Point::new(1, 0), &font, b"AB").unwrap();
    assert_eq!(ps.position(), Point::new(11, 0));
    assert_eq!(ps.pixels()[0], 1);
    assert_eq!(ps.pixels()[6], 1);
    // An opaque rectangle is absolute and still applies when the string is empty.
    let before = ps.position();
    ps.char_string_pos(
        &font,
        b"",
        dcpu32_gpi::font::CHS_OPAQUE,
        Some(dcpu32_gpi::Rect::new(0, 0, 1, 1)),
        &[],
    )
    .unwrap();
    assert_eq!(ps.pixels()[0], 0);
    assert_eq!(ps.pixels()[6], 1);
    assert_eq!(ps.position(), before);
    assert!(ps
        .char_string_pos(&font, b"AB", dcpu32_gpi::font::CHS_VECTOR, None, &[1])
        .is_err());
    assert_eq!(ps.position(), before);
    let mut pair = [KerningPair::default()];
    ImageFont::parse(&definition)
        .unwrap()
        .query_kerning_pairs(&mut pair)
        .unwrap();
    assert_eq!(
        pair[0],
        KerningPair {
            first: 65,
            second: 86,
            amount: -2
        }
    );
    definition[180] = 2;
    assert!(ImageFont::parse(&definition).is_err());
}

#[test]
#[ignore = "uses original OS/2 FONTS.DLL"]
fn logical_font_selection_enumeration_and_saved_ps_share_match_ids() {
    use dcpu32_gpi::logical_font::{FontAttrs, FontCatalog, FontMatch, SetId};
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts: Vec<_> = (1002..=1015)
        .map(|id| ImageFont::from_module(&bytes, id).unwrap())
        .collect();
    let catalog = FontCatalog {
        public: &fonts[..1],
        private: &fonts[1..],
    };
    let mut buffer = [0; 208];
    assert_eq!(
        catalog.query_fonts(3, None, 208, &mut buffer).unwrap(),
        (1, 13)
    );
    assert_eq!(catalog.query_fonts(2, None, 208, &mut []).unwrap(), (0, 13));
    assert_eq!(
        catalog
            .query_fonts(2, Some(fonts[1].face()), 208, &mut buffer)
            .unwrap()
            .0,
        1
    );
    let match_id = u32::from_le_bytes(buffer[204..].try_into().unwrap());
    assert_eq!(match_id, 2);
    let mut pixels = [0; 32];
    let mut ps = Gpi::new(&mut pixels, 32, 1, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_font_catalog(catalog).unwrap();
    let mut fattrs = [0u8; 58];
    fattrs[..2].copy_from_slice(&58u16.to_le_bytes());
    fattrs[4..8].copy_from_slice(&match_id.to_le_bytes());
    let attrs = FontAttrs::parse(&fattrs).unwrap();
    assert_eq!(
        ps.create_log_font(254, Some(*b"selected"), &attrs).unwrap(),
        FontMatch::Exact
    );
    ps.set_char_set(254).unwrap();
    let mut selected_box = [Point::default(); 5];
    let mut physical_box = [Point::default(); 5];
    ps.query_text_box(None, b"AA", &mut selected_box).unwrap();
    ps.query_text_box(&fonts[1], b"AA", &mut physical_box)
        .unwrap();
    assert_eq!(selected_box, physical_box);
    let saved = ps.save().unwrap();
    ps.set_char_set(0).unwrap();
    assert!(ps.delete_set_id(254).is_err());
    ps.restore(saved).unwrap();
    ps.current_font_metrics(&mut buffer).unwrap();
    assert_eq!(
        u32::from_le_bytes(buffer[204..].try_into().unwrap()),
        match_id
    );
    assert_eq!(
        ps.create_log_font(
            1,
            None,
            &FontAttrs {
                face: b"missing",
                ..Default::default()
            }
        )
        .unwrap(),
        FontMatch::Substitute
    );
    assert!(ps.create_log_font(1, None, &attrs).is_err());
    let mut ids = [SetId {
        id: 0,
        kind: 0,
        name: [0; 8],
    }; 2];
    ps.query_set_ids(&mut ids).unwrap();
    assert_eq!(ids[0].id, 1);
    assert_eq!(ids[1].name, *b"selected");
    ps.set_char_set(0).unwrap();
    assert_eq!(ps.marker_set(), 0);
    ps.set_marker_set(254).unwrap();
    assert!(ps.set_marker_set(255).is_err());
    assert_eq!(ps.char_set(), 0);
    assert!(ps.delete_set_id(254).is_err());
    let saved = ps.save().unwrap();
    ps.set_marker_set(0).unwrap();
    assert!(ps.delete_set_id(-1).is_err());
    ps.restore(saved).unwrap();
    assert_eq!(ps.marker_set(), 254);
    ps.set_marker_set(0).unwrap();
    ps.delete_set_id(-1).unwrap();
    assert_eq!(ps.number_set_ids(), 0);
    assert!(ps.set_char_set(254).is_err());
    assert_eq!(
        ps.create_log_font(
            1,
            None,
            &FontAttrs {
                face: b"Courier",
                ..Default::default()
            }
        )
        .unwrap(),
        FontMatch::Exact
    );
}

#[test]
#[ignore = "requires OS/2 FONTS.DLL"]
fn retained_character_set_resolves_logical_font_and_restores_selection() {
    use dcpu32_gpi::{
        logical_font::{FontAttrs, FontCatalog}, metafile::CoordinateFormat::PcLong,
        pmgre::{CHAR_MODE_MASK, CHAR_SET_MASK}, segments::{DrawMode, SegmentStore},
        AM_PRESERVE, CM_MODE1, CM_MODE2,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1002).unwrap()];
    let mut surface = [0; 9];
    let mut ps = Gpi::new(&mut surface, 3, 3, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_font_catalog(FontCatalog { public: &[], private: &fonts }).unwrap();
    ps.create_log_font(254, None, &FontAttrs { face: b"Courier", ..Default::default() }).unwrap();
    ps.set_char_set(254).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    ps.set_char_set(0).unwrap();
    assert!(ps.delete_set_id(254).is_err());
    assert!(ps.delete_set_id(-1).is_err());
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.char_set(), 254);

    let mut bundle = [0; 16];
    bundle[14] = CM_MODE2 as u8;
    ps.set_attrs(2, CHAR_SET_MASK | CHAR_MODE_MASK, 0, &bundle).unwrap();
    assert_eq!((ps.char_set(), ps.char_mode()), (0, CM_MODE2));
    ps.pop_attributes(1).unwrap();
    assert_eq!((ps.char_set(), ps.char_mode()), (254, CM_MODE2));
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.char_mode(), CM_MODE1);

    ps.set_attr_mode(0).unwrap();
    ps.set_char_set(0).unwrap();
    let mut store = SegmentStore::new();
    store.set_draw_mode(DrawMode::Retain).unwrap();
    store.open(1).unwrap();
    assert!(store.set_character_set(&mut ps, 253).is_err());
    assert!(store.set_character_set(&mut ps, 255).is_err());
    assert_eq!(store.element_pointer(), 0);
    store.set_character_set(&mut ps, 254).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    store.set_character_set(&mut ps, 0).unwrap();
    store.pop_attributes(&mut ps, 1).unwrap();
    store.close().unwrap();
    assert_eq!(ps.char_set(), 0);
    let mut data = [0; 6];
    assert_eq!(store.get_data(1, &mut 0, &mut None, &mut data), Ok(6));
    assert_eq!(data, [0x38, 254, 0x78, 0, 0x3f, 0]);

    ps.set_attr_mode(0).unwrap();
    store.put_data(PcLong, &data, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.char_set(), 254);
    let mut logical = [Point::default(); 5];
    let mut physical = [Point::default(); 5];
    ps.query_text_box(None, b"AA", &mut logical).unwrap();
    ps.query_text_box(&fonts[0], b"AA", &mut physical).unwrap();
    assert_eq!(logical, physical);
    ps.set_char_set(0).unwrap();
    ps.delete_set_id(254).unwrap();
    assert!(store.draw_segment(1, &mut ps).is_err());
    assert_eq!(ps.char_set(), 0);
}

#[test]
#[ignore = "requires OS/2 FONTS.DLL"]
fn retained_character_strings_advance_pen_and_replay_glyphs() {
    use dcpu32_gpi::{
        logical_font::FontCatalog,
        metafile::CoordinateFormat::{PcLong, S370Short},
        segments::{DrawMode, PointOrderStorage, SegmentAttr, SegmentStore},
        GpiError, MixMode, CM_MODE2,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1002).unwrap()];
    let catalog = FontCatalog { public: &[], private: &fonts };
    let start = Point::new(4, 5);
    let end = Point::new(50, 5);
    let mut at_order = [0; 11];
    let mut current_order = [0; 3];
    let mut at = PointOrderStorage { bytes: Some(&mut at_order) };
    let mut current = PointOrderStorage { bytes: Some(&mut current_order) };
    let mut pixels = [0; 64 * 24];
    let mut expected = [0; 64 * 24];
    let mut ps = Gpi::new(&mut pixels, 64, 24, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut direct = Gpi::new(&mut expected, 64, 24, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    for space in [&mut ps, &mut direct] {
        space.set_font_catalog(catalog).unwrap();
        space.set_foreground(-2).unwrap();
    }

    let mut store = SegmentStore::new();
    store.set_draw_mode(DrawMode::Retain).unwrap();
    store.open(1).unwrap();
    assert_eq!(store.character_string(&mut ps, Some(start), b"AA", Some(&mut at)), Err(GpiError::CAPACITY));
    assert!(at.bytes.is_some());
    assert_eq!(store.element_pointer(), 0);
    store.character_string(&mut ps, Some(start), b"A", Some(&mut at)).unwrap();
    store.character_string(&mut ps, None, b"B", Some(&mut current)).unwrap();
    store.line_to(&mut ps, end).unwrap();
    store.close().unwrap();
    assert_eq!(ps.position(), Point::default());
    assert!(ps.pixels().iter().all(|&pel| pel == 0));
    let mut wire = [0; 16];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(S370Short), &mut wire), Ok(16));
    assert_eq!(wire, [0xf1, 5, 0, 4, 0, 5, b'A', 0xb1, 1, b'B', 0x81, 4, 0, 50, 0, 5]);

    direct.char_string_at(start, None, b"AB").unwrap();
    let text_end = direct.position();
    assert!(text_end.x > start.x);
    direct.line(end).unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.position(), end);
    assert_eq!(ps.pixels(), direct.pixels());

    ps.erase();
    assert_eq!(store.put_data(S370Short, &wire[..10], &mut 0, &mut ps), Ok(()));
    assert_eq!(ps.position(), text_end);
    store.put_data(S370Short, &wire[10..], &mut 0, &mut ps).unwrap();
    assert_eq!(ps.pixels(), direct.pixels());
    assert!(store.put_data(PcLong, &[0xf1, 2, 0, 0], &mut 0, &mut ps).is_err());

    ps.erase();
    store.set_segment_attr(1, SegmentAttr::Dynamic, true).unwrap();
    store.draw_dynamics(&mut ps).unwrap();
    assert_eq!(ps.pixels(), direct.pixels());
    for space in [&mut ps, &mut direct] {
        space.set_char_mode(CM_MODE2).unwrap();
        space.set_char_angle(Point::new(0, 1)).unwrap();
    }
    direct.set_mix(MixMode::Xor).unwrap();
    direct.char_string_at(start, None, b"AB").unwrap();
    direct.line(end).unwrap();
    store.remove_dynamics(1, 1, &mut ps).unwrap();
    assert_eq!(ps.char_angle(), Point::new(1, 0));
    assert_eq!(ps.pixels(), direct.pixels());
}

#[test]
#[ignore = "requires OS/2 FONTS.DLL"]
fn ordinary_segments_reset_selected_sets_without_deleting_their_bindings() {
    use dcpu32_gpi::bitmap::{Bitmap, BitmapInfo};
    use dcpu32_gpi::logical_font::{FontAttrs, FontCatalog};
    use dcpu32_gpi::segments::{SegmentAttr, SegmentStore};

    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1002).unwrap()];
    let pattern = Bitmap::new(BitmapInfo { width: 1, height: 1, bits: 1 }, &[], &[0; 4]).unwrap();
    let mut buffer = [0; 4];
    let mut ps = Gpi::new(&mut buffer, 2, 2, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_font_catalog(FontCatalog { public: &[], private: &fonts }).unwrap();
    ps.create_log_font(1, None, &FontAttrs::default()).unwrap();
    ps.set_bitmap_id(2, &pattern).unwrap();
    let mut segments = SegmentStore::new();
    segments.set_initial_segment_attr(SegmentAttr::Dynamic, false);
    segments.open(1).unwrap();
    segments.close().unwrap();
    for fast in [true, false] {
        segments.set_segment_attr(1, SegmentAttr::FastChain, fast).unwrap();
        ps.set_char_set(1).unwrap();
        ps.set_marker_set(1).unwrap();
        ps.set_pattern_set(2).unwrap();
        segments.draw_segment(1, &mut ps).unwrap();
        let sets = (ps.char_set(), ps.marker_set(), ps.pattern_set());
        assert_eq!(sets, if fast { (1, 1, 2) } else { (0, 0, 0) });
        assert!(core::ptr::eq(ps.query_bitmap_handle(2).unwrap(), &pattern));
    }
    ps.set_char_set(1).unwrap();
    ps.set_marker_set(1).unwrap();
}

#[test]
#[ignore = "requires OS/2 FONTS.DLL"]
fn retained_positioned_text_preserves_flags_and_signed_increments() {
    use dcpu32_gpi::{
        font::{CHS_CLIP, CHS_LEAVEPOS, CHS_OPAQUE, CHS_VECTOR}, logical_font::FontCatalog,
        metafile::CoordinateFormat::{PcLong, S370Short}, pmgre::TextRun,
        segments::{DrawMode, PointOrderStorage, SegmentAttr, SegmentStore}, Rect,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1002).unwrap()];
    let start = Point::new(8, 6);
    let rect = Rect::new(-1, 3, 33, 17);
    let text = TextRun { bytes: b"ABC", flags: CHS_OPAQUE | CHS_CLIP | CHS_LEAVEPOS | CHS_VECTOR,
        rect: Some(rect), increments: &[9, -3, 6] };
    let mut order = [0; 48];
    let mut long_order = [0; 324];
    let mut storage = PointOrderStorage { bytes: Some(&mut order) };
    let mut long_storage = PointOrderStorage { bytes: Some(&mut long_order) };
    let mut actual = [1; 40 * 24];
    let mut expected = [1; 40 * 24];
    let mut ps = Gpi::new(&mut actual, 40, 24, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut direct = Gpi::new(&mut expected, 40, 24, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    for space in [&mut ps, &mut direct] {
        space.set_font_catalog(FontCatalog { public: &[], private: &fonts }).unwrap();
        space.set_foreground(-2).unwrap();
    }

    let mut store = SegmentStore::new();
    store.set_draw_mode(DrawMode::Retain).unwrap();
    store.open(1).unwrap();
    let invalid = TextRun { increments: &[9], ..text };
    assert!(store.character_string_pos(&mut ps, Some(start), &invalid, Some(&mut storage)).is_err());
    assert_eq!(store.element_pointer(), 0);
    store.character_string_pos(&mut ps, Some(start), &text, Some(&mut storage)).unwrap();
    assert_eq!(store.query_element_info().unwrap(), (0xfef0, &[][..], 48));
    store.close().unwrap();
    assert_eq!(ps.position(), Point::default());
    assert!(ps.pixels().iter().all(|&pel| pel == 1));

    let mut long = [0; 48];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcLong), &mut long), Ok(long.len()));
    assert_eq!(&long[..14], &[0xfe, 0xf0, 0, 44, 8, 0, 0, 0, 6, 0, 0, 0, 0xd0, 0]);
    assert_eq!(&long[30..], &[0, 3, b'A', b'B', b'C', 0, 9, 0, 0, 0, 0xfd, 0xff, 0xff, 0xff, 6, 0, 0, 0]);
    let mut short = [0; 30];
    assert_eq!(store.get_data(1, &mut 0, &mut Some(S370Short), &mut short), Ok(short.len()));
    assert_eq!(short, [0xfe, 0xf0, 0, 26, 0, 8, 0, 6, 0xd0, 0, 0xff, 0xff, 0, 3, 0, 33, 0, 17,
        0, 3, b'A', b'B', b'C', 0, 0, 9, 0xff, 0xfd, 0, 6]);

    direct.char_string_pos_at(start, None, text.bytes, text.flags, text.rect, text.increments).unwrap();
    store.draw_segment(1, &mut ps).unwrap();
    assert_eq!(ps.position(), start);
    assert_eq!(ps.pixels(), direct.pixels());
    assert!(ps.pixels().contains(&0));
    store.put_data(S370Short, &short, &mut 0, &mut ps).unwrap();
    assert_eq!(ps.position(), start);
    assert_eq!(ps.pixels(), direct.pixels());
    let malformed = [0xfe, 0xb0, 0, 5, 0, 0, 0, 0, 0];
    assert!(store.put_data(S370Short, &malformed, &mut 0, &mut ps).is_err());

    let before = ps.pixels().to_vec();
    store.set_segment_attr(1, SegmentAttr::Dynamic, true).unwrap();
    store.draw_dynamics(&mut ps).unwrap();
    assert_ne!(ps.pixels(), before);
    store.remove_dynamics(1, 1, &mut ps).unwrap();
    assert_eq!(ps.pixels(), before);

    let long_run = TextRun { bytes: &[b'A'; 300], flags: 0, rect: None, increments: &[] };
    store.open(2).unwrap();
    store.character_string_pos(&mut ps, None, &long_run, Some(&mut long_storage)).unwrap();
    assert_eq!(store.query_element_info().unwrap(), (0xfeb0, &[][..], 324));
    store.close().unwrap();
    let mut long_data = [0; 324];
    assert_eq!(store.get_data(2, &mut 0, &mut None, &mut long_data), Ok(long_data.len()));
    assert_eq!(&long_data[..4], &[0xfe, 0xb0, 1, 0x40]);
    assert_eq!(&long_data[22..24], &[1, 44]);
    store.put_data(PcLong, &long_data, &mut 0, &mut ps).unwrap();
    assert!(ps.position().x > start.x + 300);
}

#[test]
fn logical_font_request_reads_the_1_1_record_layout() {
    use dcpu32_gpi::logical_font::FontAttrs;
    let mut raw = [0; 58];
    raw[..2].copy_from_slice(&58u16.to_le_bytes());
    raw[8..13].copy_from_slice(b"Helv\0");
    raw[42..44].copy_from_slice(&850u16.to_le_bytes());
    raw[44..48].copy_from_slice(&13i32.to_le_bytes());
    raw[54..56].copy_from_slice(&123i16.to_le_bytes());
    raw[56..].copy_from_slice(&2u16.to_le_bytes());
    let attrs = FontAttrs::parse(&raw).unwrap();
    assert_eq!(
        (attrs.face, attrs.code_page, attrs.height, attrs.font_use),
        (&b"Helv"[..], 850, 13, 2)
    );
    assert!(FontAttrs::parse(&raw[..56]).is_err());
    raw[0] = 56;
    assert!(FontAttrs::parse(&raw).is_err());
}

#[test]
#[ignore = "uses the original multilingual Courier strike"]
fn all_graphics_code_pages_select_the_expected_physical_glyph() {
    use dcpu32_gpi::logical_font::{FontAttrs, FontCatalog};
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let fonts = [ImageFont::from_module(&bytes, 1002).unwrap()];
    let mut surface = [0; 160];
    let mut ps =
        Gpi::new_with_code_page(&mut surface, 16, 10, &[Rgb::BLACK, Rgb::WHITE], 437).unwrap();
    ps.set_font_catalog(FontCatalog {
        public: &fonts,
        private: &[],
    })
    .unwrap();
    let saved = ps.save().unwrap();
    for (page, byte, id) in [
        (437, 0xe0, 280),
        (850, 0xe0, 224),
        (860, 0x84, 198),
        (863, 0x84, 182),
        (865, 0xaf, 207),
        (500, 0xc1, 65),
    ] {
        ps.set_cp(page).unwrap();
        ps.erase();
        ps.char_string_at(Point::new(0, 1), None, &[byte]).unwrap();
        let physical = fonts[0].glyph(id);
        for row in 0..10 {
            for x in 0..16 {
                assert_eq!(
                    ps.pixels()[row * 16 + x] != 0,
                    physical.pixel(x as u16, row as u16),
                    "CP{page} {byte:#04x} ({x},{row})"
                );
            }
        }
        let mut width = [0];
        ps.current_width_table(u16::from(byte), &mut width).unwrap();
        assert_eq!(width[0], physical.advance);
    }
    assert!(ps.set_cp(9999).is_err());
    assert_eq!(ps.query_cp(), 500);
    ps.restore(saved).unwrap();
    assert_eq!(ps.query_cp(), 437);
    ps.create_log_font(
        1,
        None,
        &FontAttrs {
            code_page: 500,
            ..Default::default()
        },
    )
    .unwrap();
    ps.set_char_set(1).unwrap();
    ps.erase();
    ps.char_string_at(Point::new(0, 1), None, &[0xc1]).unwrap();
    assert_eq!(ps.pixels()[2 * 16 + 3], 1);
    let glyph = fonts[0].glyph(65);
    ps.set_marker_set(1).unwrap();
    ps.set_char_set(0).unwrap();
    ps.set_marker(0xc1).unwrap();
    ps.set_marker_box(i32::from(glyph.width) << 16, i32::from(glyph.height) << 16)
        .unwrap();
    ps.erase();
    ps.marker(Point::new(i32::from(glyph.width / 2), 5))
        .unwrap();
    for row in 0..glyph.height {
        for col in 0..glyph.width {
            assert_eq!(
                ps.pixels()[usize::from(row) * 16 + usize::from(col)] != 0,
                glyph.pixel(col, row)
            );
        }
    }
    ps.set_marker_set(0).unwrap();
    ps.set_pattern_set(1).unwrap();
    ps.set_pattern(0xc1).unwrap();
    ps.save().unwrap();
    ps.set_pattern_set(0).unwrap();
    assert!(ps.delete_set_id(1).is_err());
    ps.restore(-1).unwrap();
    ps.erase();
    let region =
        dcpu32_gpi::region::Region::from_rects(&[dcpu32_gpi::Rect::new(0, 0, 16, 10)]).unwrap();
    ps.paint_region(&region).unwrap();
    for row in 0..10 {
        for col in 0..16 {
            assert_eq!(
                ps.pixels()[row * 16 + col] != 0,
                glyph.pixel(col as u16 % glyph.width, row as u16)
            );
        }
    }
    // Background overpaint also reaches clear pels inside glyph and marker cells.
    ps.set_background(-1).unwrap();
    ps.set_back_mix(2);
    ps.set_char_set(1).unwrap();
    ps.set_marker_set(1).unwrap();
    for marker in [false, true] {
        ps.set_pattern_set(0).unwrap();
        ps.set_pattern(16).unwrap();
        ps.paint_region(&region).unwrap();
        if marker {
            ps.marker(Point::new(i32::from(glyph.width / 2), 5))
                .unwrap();
        } else {
            ps.char_string_at(Point::new(0, 1), None, &[0xc1]).unwrap();
        }
        for row in 0..10 {
            for col in 0..16 {
                let expected =
                    col >= usize::from(glyph.width) || glyph.pixel(col as u16, row as u16);
                assert_eq!(ps.pixels()[row * 16 + col] != 0, expected);
            }
        }
    }
}

#[test]
#[ignore = "uses OS/2 FONTS.DLL, including the outline strikes"]
fn file_descriptions_list_all_font_types_and_report_remaining_records() {
    use dcpu32_gpi::font::query_font_file_descriptions;
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    assert_eq!(
        query_font_file_descriptions(&bytes, &mut []).unwrap(),
        (0, 18)
    );
    let mut desc = [[[0; 32]; 2]; 18];
    assert_eq!(
        query_font_file_descriptions(&bytes, &mut desc[..2]).unwrap(),
        (2, 16)
    );
    assert_eq!(
        query_font_file_descriptions(&bytes, &mut desc).unwrap(),
        (18, 0)
    );
    assert_eq!(&desc[0][1][..8], b"Courier\0");
    assert_eq!(&desc[15][0][..8], b"Courier\0");
    assert_eq!(&desc[15][1][..14], b"Courier Italic");
    assert_eq!(&desc[17][0][..4], b"URW\0");
    assert_eq!(&desc[17][1][..5], b"SANS\0");
    assert!(query_font_file_descriptions(&bytes[..1000], &mut []).is_err());
}

#[test]
#[ignore = "requires OS/2 1.10 build 4.99 FONTS.DLL"]
fn private_module_strikes_remain_available_to_other_spaces() {
    use dcpu32_gpi::{
        font::visit_image_fonts,
        logical_font::{FontAttrs, FontCatalog},
        GpiError,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let mut fonts = Vec::new();
    visit_image_fonts(&bytes, |f| {
        fonts.push(f);
        Ok(())
    })
    .unwrap();
    assert_eq!(fonts.len(), 18);
    for (i, font) in fonts.iter().enumerate() {
        let mut metrics = [0; 208];
        font.query_font_metrics(&mut metrics).unwrap();
        assert_eq!(&metrics[204..], &(1002 + i as u32).to_le_bytes());
    }
    assert_eq!(
        visit_image_fonts(&bytes, |_| Err(GpiError::CAPACITY)),
        Err(GpiError::CAPACITY)
    );
    let mut a = [0; 1];
    let mut b = [0; 1];
    let mut ps = Gpi::new(&mut a, 1, 1, &[Rgb::BLACK]).unwrap();
    let mut other = Gpi::new(&mut b, 1, 1, &[Rgb::BLACK]).unwrap();
    other.load_private_fonts(&fonts).unwrap();
    ps.set_font_catalog(FontCatalog {
        public: &fonts[..1],
        private: &[],
    })
    .unwrap();
    ps.create_log_font(2, None, &FontAttrs::default()).unwrap();
    ps.load_private_fonts(&fonts).unwrap();
    let helvetica = FontAttrs {
        face: b"Helvetica",
        ..FontAttrs::default()
    };
    ps.create_log_font(1, None, &helvetica).unwrap();
    ps.load_private_fonts(&fonts).unwrap();
    assert_eq!(ps.query_fonts(2, None, 0, &mut []), Ok((0, 18)));
    assert!(ps.unload_private_fonts(&fonts).is_err());
    ps.set_char_set(1).unwrap();
    assert_eq!(ps.current_font().unwrap().face(), b"Helvetica");
    ps.set_char_set(2).unwrap();
    ps.delete_set_id(1).unwrap();
    ps.unload_private_fonts(&fonts).unwrap();
    assert!(ps.unload_private_fonts(&fonts).is_err());
    assert_eq!(ps.current_font().unwrap().face(), b"Courier");
    assert_eq!(ps.query_fonts(2, None, 0, &mut []), Ok((0, 0)));
    assert_eq!(other.query_fonts(2, None, 0, &mut []), Ok((0, 18)));
    other.create_log_font(1, None, &helvetica).unwrap();
    other.set_char_set(1).unwrap();
    assert_eq!(other.current_font().unwrap().face(), b"Helvetica");
}

#[test]
#[ignore = "requires OS/2 FONTS.DLL"]
fn character_colors_and_mix_only_affect_text() {
    use dcpu32_gpi::GpiError;
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1002).unwrap();
    let mut surface = [0; 160];
    let mut ps = Gpi::new(&mut surface, 16, 10, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-1).unwrap();
    let mut paint = [0; 12];
    paint[..4].copy_from_slice(&(-2i32).to_le_bytes());
    paint[4..8].copy_from_slice(&(-1i32).to_le_bytes());
    paint[8] = 4;
    paint[10] = 2;
    ps.set_attrs(2, 15, 0, &paint).unwrap();
    let mut read = [0; 12];
    ps.query_attrs(2, 15, &mut read).unwrap();
    assert_eq!(read, paint);
    let saved = ps.save().unwrap();
    ps.set_foreground(-1).unwrap();
    ps.set_back_mix(5);
    ps.restore(saved).unwrap();
    ps.query_attrs(2, 15, &mut read).unwrap();
    assert_eq!(read, paint);
    paint[..4].copy_from_slice(&(-1i32).to_le_bytes());
    paint[10] = 17;
    assert_eq!(ps.set_attrs(2, 15, 0, &paint), Err(GpiError::INVALID_MIX));
    let start = Point::new(0, 1);
    let dot = Point::new(3, 7);
    ps.char_string_at(start, &font, b"A").unwrap();
    assert_eq!(ps.pel_at(dot), Ok(Rgb::WHITE));
    ps.char_string_at(start, &font, b"A").unwrap();
    assert_eq!(ps.pel_at(dot), Ok(Rgb::BLACK));
    assert_eq!(ps.foreground(), -1);
    ps.set_attrs(2, 15, 15, &[]).unwrap();
    assert_eq!(ps.query_attrs(2, 15, &mut read).unwrap() & 15, 15);
    ps.set_foreground(-1).unwrap();
    ps.set_background(-2).unwrap();
    ps.set_back_mix(2);
    ps.char_string_at(start, &font, b"A").unwrap();
    assert_eq!(ps.pel_at(dot), Ok(Rgb::BLACK));
    assert_eq!(ps.pel_at(Point::new(0, 7)), Ok(Rgb::WHITE));
}

#[test]
#[ignore = "requires OS/2 FONTS.DLL"]
fn raster_character_mode_round_trip_and_vector_rejection() {
    use dcpu32_gpi::{
        font::CHS_OPAQUE, segments::SegmentStore, GpiError, Rect, CM_MODE1, CM_MODE2, CM_MODE3,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1002).unwrap();
    let mut surface = [1; 160];
    let mut ps = Gpi::new(&mut surface, 16, 10, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let mut store = SegmentStore::new();
    assert_eq!(store.query_char_mode(&ps), Ok(CM_MODE1));
    store.open(1).unwrap();
    assert!(store.query_char_mode(&ps).is_err());
    store.close().unwrap();
    let mut bundle = [0; 16];
    bundle[14] = 2;
    ps.set_attrs(2, 0x20, 0, &bundle).unwrap();
    let saved = ps.save().unwrap();
    ps.set_char_mode(CM_MODE3).unwrap();
    assert_eq!(
        ps.char_string_pos_at(
            Point::new(5, 2),
            &font,
            b"A",
            CHS_OPAQUE,
            Some(Rect::new(0, 0, 16, 10)),
            &[]
        ),
        Err(GpiError::UNSUPPORTED)
    );
    assert_eq!(ps.position(), Point::default());
    assert_eq!(ps.pixels(), &[1; 160]);
    let mut corners = [Point::new(-1, -1); 5];
    assert!(ps.query_text_box(&font, b"A", &mut corners).is_err());
    assert_eq!(corners, [Point::new(-1, -1); 5]);
    ps.restore(saved).unwrap();
    assert_eq!(ps.char_mode(), CM_MODE2);
    assert_eq!(ps.query_attrs(2, 0x20, &mut bundle).unwrap() & 0x20, 0);
    assert_eq!(&bundle[14..], &[2, 0]);
    for invalid in [0, -1, 4, 0x10002] {
        ps.set_char_mode(invalid).unwrap();
        assert_eq!(ps.char_mode(), CM_MODE1);
    }
}

#[test]
#[ignore = "requires OS/2 FONTS.DLL"]
fn retained_character_vectors_restore_attributes_and_glyph_baseline() {
    use dcpu32_gpi::{
        metafile::CoordinateFormat::{PcShort, S370Short},
        pmgre::{CHAR_ANGLE_MASK, CHAR_SHEAR_MASK}, segments::SegmentStore,
        GpiError, AM_PRESERVE, CM_MODE2,
    };
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1002).unwrap();
    let mut surface = [0; 32 * 32];
    let mut ps = Gpi::new(&mut surface, 32, 32, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_char_box(8 << 16, 10 << 16).unwrap();
    ps.set_char_mode(CM_MODE2).unwrap();
    ps.set_attr_mode(AM_PRESERVE).unwrap();
    let angle = Point::new(0, 7);
    let shear = Point::new(-3, 5);
    let horizontal = Point::new(1, 0);
    let upright = Point::new(0, 1);
    let mut store = SegmentStore::new();
    let mut little = [0; 12];
    let mut big = [0; 12];
    store.open(1).unwrap();
    store.set_character_angle(&mut ps, angle).unwrap();
    assert_eq!(store.set_character_shear(&mut ps, horizontal), Err(GpiError::INVALID_PARAMETER));
    assert_eq!(store.element_pointer(), 1);
    store.set_character_shear(&mut ps, shear).unwrap();
    store.close().unwrap();
    assert_eq!(store.get_data(1, &mut 0, &mut Some(PcShort), &mut little), Ok(12));
    assert_eq!(little, [0x74, 4, 0, 0, 7, 0, 0x75, 4, 0xfd, 0xff, 5, 0]);
    assert_eq!(store.get_data(1, &mut 0, &mut Some(S370Short), &mut big), Ok(12));
    assert_eq!(big, [0x74, 4, 0, 0, 0, 7, 0x75, 4, 0xff, 0xfd, 0, 5]);

    let mut consumed = 0;
    store.put_data(S370Short, &big, &mut consumed, &mut ps).unwrap();
    assert_eq!(consumed, big.len());
    assert_eq!((ps.char_angle(), ps.char_shear()), (angle, shear));
    let start = Point::new(4, 4);
    let mut origins = [Point::default(); 2];
    ps.query_char_string_pos_at(start, &font, b"AA", None, &mut origins).unwrap();
    assert_eq!(origins, [start, Point::new(4, 12)]);
    store.put_data(S370Short, &[0x3f, 0, 0x3f, 0], &mut consumed, &mut ps).unwrap();
    assert_eq!((ps.char_angle(), ps.char_shear()), (horizontal, upright));
    ps.query_char_string_pos_at(start, &font, b"AA", None, &mut origins).unwrap();
    assert_eq!(origins, [start, Point::new(12, 4)]);

    let mut attrs = [0; 40];
    attrs[28..32].copy_from_slice(&angle.y.to_le_bytes());
    attrs[32..36].copy_from_slice(&shear.x.to_le_bytes());
    attrs[36..40].copy_from_slice(&shear.y.to_le_bytes());
    ps.set_attrs(2, CHAR_ANGLE_MASK | CHAR_SHEAR_MASK, 0, &attrs).unwrap();
    ps.pop_attributes(1).unwrap();
    assert_eq!((ps.char_angle(), ps.char_shear()), (horizontal, shear));
    ps.pop_attributes(1).unwrap();
    assert_eq!(ps.char_shear(), upright);
}

#[test]
#[ignore = "requires OS/2 FONTS.DLL"]
fn rotated_raster_baseline_moves_origins_without_rotating_glyphs() {
    use dcpu32_gpi::{CM_MODE1, CM_MODE2};
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1002).unwrap();
    let mut surface = [0; 32 * 32];
    let mut ps = Gpi::new(&mut surface, 32, 32, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    let start = Point::new(4, 4);
    let mut pos = [Point::default(); 2];
    ps.set_char_box(8 << 16, 10 << 16).unwrap();
    ps.set_char_angle(Point::new(0, 7)).unwrap();
    ps.set_char_mode(CM_MODE1).unwrap();
    ps.query_char_string_pos_at(start, &font, b"AA", None, &mut pos)
        .unwrap();
    assert_eq!(pos, [start, Point::new(12, 4)]);
    ps.set_char_mode(CM_MODE2).unwrap();
    ps.query_char_string_pos_at(start, &font, b"AA", None, &mut pos)
        .unwrap();
    assert_eq!(pos, [start, Point::new(4, 12)]);
    ps.char_string_at(start, &font, b"AA").unwrap();
    assert_eq!(ps.position(), Point::new(4, 20));
    assert_eq!(ps.pel_at(Point::new(7, 10)), Ok(Rgb::WHITE));
    assert_eq!(ps.pel_at(Point::new(7, 18)), Ok(Rgb::WHITE));
    let mut bounds = [Point::default(); 5];
    ps.query_text_box(&font, b"AA", &mut bounds).unwrap();
    assert_eq!(bounds[0], Point::new(0, 9));
    assert_eq!(bounds[4], Point::new(16, 0));
    ps.set_char_angle(Point::new(3, -4)).unwrap();
    ps.query_char_string_pos_at(start, &font, b"AA", Some(&[10, 5]), &mut pos)
        .unwrap();
    assert_eq!(pos, [start, Point::new(10, -4)]);
    ps.set_char_angle(Point::default()).unwrap();
    assert_eq!(ps.char_angle(), Point::new(1, 0));
}

#[test]
#[ignore = "requires OS/2 FONTS.DLL"]
fn raster_box_scales_accumulated_spacing_in_mode_two() {
    let bytes = std::fs::read(std::env::var_os("OS2_FONTS_DLL").unwrap()).unwrap();
    let font = ImageFont::from_module(&bytes, 1002).unwrap();
    let mut surface = [0; 32 * 16];
    let mut ps = Gpi::new(&mut surface, 32, 16, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    assert_eq!(ps.char_box(), Ok(Point::new(9 << 16, 14 << 16)));
    ps.set_char_mode(dcpu32_gpi::CM_MODE2).unwrap();
    ps.char_string_at(Point::default(), &font, b"AA").unwrap();
    assert_eq!(ps.position(), Point::new(18, 0));
    ps.save().unwrap();
    ps.set_char_box(-0x18000, 0).unwrap();
    let mut pos = [Point::default(); 4];
    ps.query_char_string_pos_at(Point::new(8, 0), &font, b"AAAA", None, &mut pos).unwrap();
    assert_eq!(pos.map(|p| p.x), [8, 6, 5, 3]);
    ps.set_char_box(0, 0).unwrap();
    ps.char_string_at(Point::new(2, 1), &font, b"AAA").unwrap();
    assert_eq!(ps.position(), Point::new(2, 1));
    let mut bundle = [0xab; 24];
    assert_eq!(ps.query_attrs(2, 0x40, &mut bundle).unwrap() & 0x40, 0);
    assert_eq!(&bundle[16..], &[0; 8]);
    // Disk 3 Helvetica 1005 has an em increment of 7 and advances of 3 and 10.
    let proportional = ImageFont::from_module(&bytes, 1005).unwrap();
    ps.set_char_box(14 << 16, 10 << 16).unwrap();
    ps.query_char_string_pos_at(Point::default(), &proportional, b"iWiW", None, &mut pos).unwrap();
    assert_eq!(pos.map(|p| p.x), [0, 6, 26, 32]);
    ps.restore(-1).unwrap();
    assert_eq!(ps.query_attrs(2, 0x40, &mut bundle).unwrap() & 0x40, 0x40);
    assert_eq!(ps.char_box(), Ok(Point::new(9 << 16, 14 << 16)));
}
