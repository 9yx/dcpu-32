use dcpu32_gpi::opentype::{OpenTypeFace, SYSTEM_FONT_PPEM};
use std::{env, fs, io};

fn main() -> io::Result<()> {
    let [font, output]: [_; 2] = env::args_os().skip(1).collect::<Vec<_>>().try_into()
        .map_err(|_| io::Error::other("usage: pm-system-masks FONT OUTPUT"))?;
    let bytes = fs::read(font)?;
    let masks = OpenTypeFace::from_bytes(&bytes, 0)
        .and_then(|face| face.prepare_mono_cache(SYSTEM_FONT_PPEM))
        .map_err(|error| io::Error::other(format!("cannot prepare glyph masks: {error:?}")))?;
    fs::write(output, masks)
}
