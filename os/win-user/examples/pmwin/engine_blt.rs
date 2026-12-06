use super::DCPU32_PMWIN_QUEUE;
use dcpu32_gpi::{pmgre::BlitSource, Gpi, Point, Rect};

#[link_section = ".text.os2.539"]
#[no_mangle]
pub extern "C" fn ENGBITBLT(
    target: &mut Gpi<'_>, source: &mut BlitSource<'_, '_>, rectangle: &Rect, source_origin: &Point,
    rop: u8,
) -> i32 {
    let points = [
        Point::new(rectangle.left, rectangle.bottom),
        Point::new(rectangle.right, rectangle.top),
        *source_origin,
    ];
    unsafe { (DCPU32_PMWIN_QUEUE.engine_blt)(target, source, points.as_ptr(), 3, i32::from(rop), 0) }
}

#[link_section = ".text.os2.540"]
#[no_mangle]
pub extern "C" fn ENGPATBLT(target: &mut Gpi<'_>, rectangle: &Rect, rop: u8) -> i32 {
    let points = [
        Point::new(rectangle.left, rectangle.bottom),
        Point::new(rectangle.right, rectangle.top),
    ];
    let mut source = BlitSource::Surface(None);
    unsafe { (DCPU32_PMWIN_QUEUE.engine_blt)(target, &mut source, points.as_ptr(), 2, i32::from(rop), 0) }
}
