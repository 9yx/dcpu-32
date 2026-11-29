//! The rectangle utility exports use the same half-open Rect as GDI.
use crate::{Error, Point, Rect};

const EMPTY_RECT: Rect = Rect::new(0, 0, 0, 0);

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
