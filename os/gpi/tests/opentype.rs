#![cfg(feature = "fontations")]

use dcpu32_gpi::opentype::{Error, OpenTypeFace, SYSTEM_FONT_PPEM};

#[test]
#[ignore = "requires an OpenType font in PM_SYSTEM_FONT"]
fn mono_cache_preserves_pels_and_advances() {
    let bytes = std::fs::read(std::env::var_os("PM_SYSTEM_FONT").unwrap()).unwrap();
    let plain = OpenTypeFace::from_bytes(&bytes, 0).unwrap();
    let cached = OpenTypeFace::from_bytes(&bytes, 0).unwrap().with_mono_cache(12);
    let prepared = OpenTypeFace::from_bytes(&bytes, 0).unwrap()
        .prepare_mono_cache(SYSTEM_FONT_PPEM).unwrap();
    assert!(!cached.seed_mono_cache(&prepared[..prepared.len() - 1]));
    let mut different_font = bytes.clone();
    different_font.push(0);
    let different = OpenTypeFace::from_bytes(&different_font, 0).unwrap()
        .with_mono_cache(SYSTEM_FONT_PPEM);
    assert!(!different.seed_mono_cache(&prepared));
    let wrong_size = OpenTypeFace::from_bytes(&bytes, 0).unwrap()
        .with_mono_cache(SYSTEM_FONT_PPEM + 1);
    assert!(!wrong_size.seed_mono_cache(&prepared));
    assert!(cached.seed_mono_cache(&prepared));
    let broad: String = (0x20..0x500).filter_map(char::from_u32).collect();
    for (size, text) in [
        (12, "Program and arguments · Программа"),
        (12, broad.as_str()),
        (12, "  Print Queue · Очередь печати \u{10ffff}"),
        (12, "  Print Queue · Очередь печати \u{10ffff}"),
        (72, "Print Queue · Очередь печати"),
    ] {
        let render = |face: &OpenTypeFace<'_>| {
            let mut pels = Vec::new();
            let width = face.rasterize::<Error>(text, size, |point| {
                pels.push(point);
                Ok(())
            }).unwrap();
            (width, pels)
        };
        assert_eq!(render(&cached), render(&plain), "size {size}, text {text:?}");
    }
}
