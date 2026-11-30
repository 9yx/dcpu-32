//! The rectangle utility exports use the same half-open Rect as GDI.
use dcpu32_gdi::{BrushHandle, DcHandle, Gdi, Rop3};

use crate::{Error, Point, Rect};

const EMPTY_RECT: Rect = Rect::new(0, 0, 0, 0);
pub(crate) const FRAME_STROKE: i32 = 1;

pub fn fill_rect(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    rect: Rect,
    brush: BrushHandle,
) -> Result<(), Error> {
    Ok(gdi.pat_copy_rects(dc, &[rect], brush)?)
}

pub fn invert_rect(gdi: &mut Gdi<'_>, dc: DcHandle, rect: Rect) -> Result<(), Error> {
    if rect.is_empty() {
        gdi.dc_from_raw(dc.raw())?;
    } else {
        gdi.pat_blt(dc, rect, Rop3::DSTINVERT)?;
    }
    Ok(())
}

pub fn frame_rect(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    rect: Rect,
    brush: BrushHandle,
) -> Result<(), Error> {
    Ok(gdi.pat_copy_rects(dc, &frame_edges(rect), brush)?)
}

pub(crate) fn frame_edges(rect: Rect) -> [Rect; 4] {
    if rect.is_empty() {
        return [EMPTY_RECT; 4];
    }
    let top_end = rect.top + FRAME_STROKE;
    let bottom_start = (rect.bottom - FRAME_STROKE).max(top_end);
    let left_end = rect.left + FRAME_STROKE;
    let right_start = (rect.right - FRAME_STROKE).max(left_end);
    [
        Rect::new(rect.left, rect.top, rect.right, top_end),
        Rect::new(rect.left, bottom_start, rect.right, rect.bottom),
        Rect::new(rect.left, top_end, left_end, bottom_start),
        Rect::new(right_start, top_end, rect.right, bottom_start),
    ]
}

pub fn set_rect(destination: &mut Rect, left: i32, top: i32, right: i32, bottom: i32) {
    *destination = Rect::new(left, top, right, bottom);
}

pub fn set_rect_empty(destination: &mut Rect) {
    *destination = EMPTY_RECT;
}

pub fn copy_rect(destination: &mut Rect, source: Rect) {
    *destination = source;
}

pub fn is_rect_empty(rect: Rect) -> bool {
    rect.is_empty()
}

pub fn pt_in_rect(rect: Rect, point: Point) -> bool {
    rect.contains(point)
}

pub fn offset_rect(rect: &mut Rect, x: i32, y: i32) -> Result<(), Error> {
    let coordinate =
        |current: i32, delta| current.checked_add(delta).ok_or(Error::InvalidParameter);
    *rect = Rect::new(
        coordinate(rect.left, x)?,
        coordinate(rect.top, y)?,
        coordinate(rect.right, x)?,
        coordinate(rect.bottom, y)?,
    );
    Ok(())
}

pub fn inflate_rect(rect: &mut Rect, x: i32, y: i32) -> Result<(), Error> {
    let add = |current: i32, delta| current.checked_add(delta).ok_or(Error::InvalidParameter);
    let sub = |current: i32, delta| current.checked_sub(delta).ok_or(Error::InvalidParameter);
    *rect = Rect::new(
        sub(rect.left, x)?,
        sub(rect.top, y)?,
        add(rect.right, x)?,
        add(rect.bottom, y)?,
    );
    Ok(())
}

pub fn intersect_rect(destination: &mut Rect, left: Rect, right: Rect) -> bool {
    let result = left.intersection(right);
    let nonempty = !result.is_empty();
    *destination = if nonempty { result } else { EMPTY_RECT };
    nonempty
}

pub fn union_rect(destination: &mut Rect, left: Rect, right: Rect) -> bool {
    *destination = match (left.is_empty(), right.is_empty()) {
        (true, true) => EMPTY_RECT,
        (true, false) => right,
        (false, true) => left,
        (false, false) => Rect::new(
            left.left.min(right.left),
            left.top.min(right.top),
            left.right.max(right.right),
            left.bottom.max(right.bottom),
        ),
    };
    !destination.is_empty()
}
