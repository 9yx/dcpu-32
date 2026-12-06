//! Monochrome mask of the standard desktop arrow, in bottom-up coordinates.

use crate::Point;

pub const ARROW_SIDE: i32 = 16;
pub const ARROW_HOTSPOT: Point = Point::new(2, 13);

/// Return the AND and XOR bits for one pel of the standard arrow.
pub fn arrow_mask(x: i32, y: i32) -> (bool, bool) {
    if !(0..ARROW_SIDE).contains(&x) || !(0..ARROW_SIDE).contains(&y) {
        return (true, false);
    }
    let ink = |x, y| {
        ((2..=13).contains(&y) && (2..=15 - y).contains(&x) && x <= 10 && y >= x - 2)
            || ((2..=7).contains(&y) && x == 9 - y / 2)
    };
    if ink(x, y) {
        (false, false)
    } else if ink(x - 1, y) || ink(x + 1, y) || ink(x, y - 1) || ink(x, y + 1) {
        (false, true)
    } else {
        (true, false)
    }
}
