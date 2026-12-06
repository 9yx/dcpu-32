use super::DCPU32_PMWIN_QUEUE;
use dcpu32_gpi::{Gpi, Point};
use dcpu32_win_user::pmwin::{EngineFontAttributes, EngineString, EngineTextOperation};

#[link_section = ".text.os2.519"]
#[no_mangle]
pub extern "C" fn ENGTEXTOUT(ps: &mut Gpi<'_>, at: &Point, text: &EngineString<'_>) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_text)(ps, &mut EngineTextOperation::Draw(*at, text.bytes)) }
}

#[link_section = ".text.os2.544"]
#[no_mangle]
pub extern "C" fn ENGSETTEXTCOLORS(ps: &mut Gpi<'_>, foreground: i32, background: i32) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_text)(ps, &mut EngineTextOperation::SetColors(foreground, background)) }
}

#[link_section = ".text.os2.545"]
#[no_mangle]
pub extern "C" fn ENGGETTEXTCOLORS(ps: &mut Gpi<'_>, out: &mut [i32; 2]) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_text)(ps, &mut EngineTextOperation::GetColors(out)) }
}

#[link_section = ".text.os2.546"]
#[no_mangle]
pub extern "C" fn ENGGETTEXTEXTENT(ps: &mut Gpi<'_>, text: &EngineString<'_>, out: &mut Point) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_text)(ps, &mut EngineTextOperation::Extent(text.bytes, out)) }
}

#[link_section = ".text.os2.547"]
#[no_mangle]
pub extern "C" fn ENGGETFONTATTRIBUTES(ps: &mut Gpi<'_>, out: &mut EngineFontAttributes) -> i32 {
    unsafe { (DCPU32_PMWIN_QUEUE.engine_text)(ps, &mut EngineTextOperation::FontAttributes(out)) }
}
