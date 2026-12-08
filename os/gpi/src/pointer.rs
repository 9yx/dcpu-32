//! Monochrome PM system pointer masks in bottom-up coordinates.

use crate::Point;

pub const ARROW_SIDE: i32 = 16;
pub const ARROW_HOTSPOT: Point = Point::new(2, 13);

/// Return the AND and XOR bits for one pel of the standard arrow.
pub fn arrow_mask(x: i32, y: i32) -> (bool, bool) {
    if !(0..ARROW_SIDE).contains(&x) || !(0..ARROW_SIDE).contains(&y) {
        return (true, false);
    }
    const INK: [u16; 14] = [
        0x2000, 0x3000, 0x3800, 0x3c00, 0x3e00, 0x3f00, 0x3f80,
        0x3fc0, 0x3fe0, 0x3e00, 0x3600, 0x2300, 0x0300, 0x0180,
    ];
    let ink = |x: i32, y: i32| {
        (0..ARROW_SIDE).contains(&x)
            && INK.get((ARROW_HOTSPOT.y - y) as usize).is_some_and(|row| row & (0x8000 >> x) != 0)
    };
    if ink(x, y) {
        (false, false)
    } else if ink(x - 1, y) || ink(x + 1, y) || ink(x, y - 1) || ink(x, y + 1) {
        (false, true)
    } else {
        (true, false)
    }
}

pub const SPTR_ARROW: i16 = 1;
pub const SPTR_TEXT: i16 = 2;
pub const SPTR_WAIT: i16 = 3;
pub const SPTR_SIZE: i16 = 4;
pub const SPTR_MOVE: i16 = 5;
pub const SPTR_SIZENWSE: i16 = 6;
pub const SPTR_SIZENESW: i16 = 7;
pub const SPTR_SIZEWE: i16 = 8;
pub const SPTR_SIZENS: i16 = 9;
pub const SPTR_APPICON: i16 = 10;
pub const SPTR_ICONINFORMATION: i16 = 11;
pub const SPTR_ICONQUESTION: i16 = 12;
pub const SPTR_ICONERROR: i16 = 13;
pub const SPTR_ICONWARNING: i16 = 14;
pub const SPTR_ILLEGAL: i16 = 18;
pub const SPTR_FILE: i16 = 19;
pub const SPTR_FOLDER: i16 = 20;
pub const SPTR_MULTFILE: i16 = 21;
pub const SPTR_PROGRAM: i16 = 22;

/// Whether this desktop resource uses the pointer or icon dimensions.
pub fn system_pointer_size(id: i16) -> Option<bool> {
    match id {
        SPTR_ARROW..=SPTR_SIZENS | SPTR_ILLEGAL..=SPTR_PROGRAM => Some(true),
        SPTR_APPICON..=SPTR_ICONWARNING => Some(false),
        _ => None,
    }
}

pub const DESKTOP_POINTER_SIDE: usize = 32;
pub const DESKTOP_MASK_BYTES: usize = DESKTOP_POINTER_SIDE * DESKTOP_POINTER_SIDE / 8;

pub fn system_masks(id: i16) -> Option<(Point, bool, [u8; DESKTOP_MASK_BYTES * 2])> {
    let pointer_size = system_pointer_size(id)?;
    let hotspot = match id {
        SPTR_ARROW => ARROW_HOTSPOT,
        _ if pointer_size => Point::new(8, 8),
        _ => Point::new(0, 0),
    };
    let mut masks = [0; DESKTOP_MASK_BYTES * 2];
    let (and, xor) = masks.split_at_mut(DESKTOP_MASK_BYTES);
    for y in 0..DESKTOP_POINTER_SIDE {
        for x in 0..DESKTOP_POINTER_SIDE {
            let (px, py) = ((x / 2) as i32, (y / 2) as i32);
            let (keep, flip) = if id == SPTR_ARROW {
                arrow_mask(x as i32, y as i32)
            } else {
                let ink = glyph(id, px, py);
                let edge = !ink && [(px - 1, py), (px + 1, py), (px, py - 1), (px, py + 1)]
                    .into_iter().any(|(x, y)| glyph(id, x, y));
                (!ink && !edge, edge)
            };
            let byte = y * (DESKTOP_POINTER_SIDE / 8) + x / 8;
            let bit = 0x80 >> (x % 8);
            if keep { and[byte] |= bit; }
            if flip { xor[byte] |= bit; }
        }
    }
    let hotspot = if id == SPTR_ARROW { hotspot } else { Point::new(hotspot.x * 2, hotspot.y * 2) };
    Some((hotspot, pointer_size, masks))
}

#[cfg(test)]
#[test]
fn desktop_arrow_uses_unscaled_pels_with_the_hotspot_on_the_tip() {
    let (hotspot, pointer_size, masks) = system_masks(SPTR_ARROW).unwrap();
    assert!(pointer_size);
    assert_eq!(hotspot, ARROW_HOTSPOT);
    let (and, xor) = masks.split_at(DESKTOP_MASK_BYTES);
    for y in 0..DESKTOP_POINTER_SIDE {
        for x in 0..DESKTOP_POINTER_SIDE {
            let byte = y * (DESKTOP_POINTER_SIDE / 8) + x / 8;
            let bit = 0x80 >> (x % 8);
            assert_eq!(
                (and[byte] & bit != 0, xor[byte] & bit != 0),
                arrow_mask(x as i32, y as i32),
            );
        }
    }
    assert_eq!(arrow_mask(hotspot.x, hotspot.y), (false, false));
}

pub(super) fn outline(x: i32, y: i32, left: i32, right: i32, bottom: i32, top: i32) -> bool {
    ((x == left || x == right) && (bottom..=top).contains(&y))
        || ((y == bottom || y == top) && (left..=right).contains(&x))
}

fn vertical_arrow(x: i32, y: i32) -> bool {
    let sideways = (x - 7).abs();
    let lengthwise = (y - 7).abs();
    (x == 7 && (1..=13).contains(&y)) || (3..=6).contains(&lengthwise) && sideways == 6 - lengthwise
}

fn diagonal_arrow(x: i32, y: i32) -> bool {
    ((2..=13).contains(&x) && x == y)
        || ((x == 2 || y == 2) && (2..=6).contains(&x) && (2..=6).contains(&y))
        || ((x == 13 || y == 13) && (9..=13).contains(&x) && (9..=13).contains(&y))
}

fn mark(x: i32, y: i32, rows: [u8; 5]) -> bool {
    (6..=8).contains(&x) && (5..=9).contains(&y) && rows[(9 - y) as usize] & (4 >> (x - 6)) != 0
}

pub(super) fn glyph(id: i16, x: i32, y: i32) -> bool {
    if !(0..ARROW_SIDE).contains(&x) || !(0..ARROW_SIDE).contains(&y) { return false; }
    let center = (x - 7).abs();
    let vertical = (y - 7).abs();
    match id {
        SPTR_TEXT => (x == 7 && (3..=12).contains(&y))
            || ((y == 3 || y == 12) && (5..=9).contains(&x)),
        SPTR_WAIT => (vertical == 5 && center <= 4)
            || ((1..=4).contains(&vertical) && center == vertical)
            || (y == 3 && center < 3),
        SPTR_SIZE => outline(x, y, 2, 9, 6, 13) || outline(x, y, 7, 13, 2, 8),
        SPTR_MOVE => vertical_arrow(x, y) || vertical_arrow(y, x),
        SPTR_SIZENWSE => diagonal_arrow(x, 15 - y),
        SPTR_SIZENESW => diagonal_arrow(x, y),
        SPTR_SIZEWE => vertical_arrow(y, x),
        SPTR_SIZENS => vertical_arrow(x, y),
        SPTR_APPICON => outline(x, y, 2, 13, 2, 13) || (y == 10 && (2..=13).contains(&x)),
        SPTR_ICONINFORMATION => outline(x, y, 2, 13, 2, 13) || mark(x, y, [2, 0, 2, 2, 7]),
        SPTR_ICONQUESTION => outline(x, y, 2, 13, 2, 13) || mark(x, y, [7, 1, 3, 0, 2]),
        SPTR_ICONERROR => outline(x, y, 2, 13, 2, 13) || mark(x, y, [5, 5, 2, 5, 5]),
        SPTR_ICONWARNING => (y == 3 && center <= 5) || ((4..=13).contains(&y) && center == (13 - y) / 2)
            || mark(x, y, [2, 2, 2, 0, 2]),
        SPTR_ILLEGAL => (center <= 5 && vertical <= 5 && (8..=9).contains(&(center + vertical)))
            || ((4..=10).contains(&x) && y == 14 - x),
        SPTR_FILE => outline(x, y, 4, 11, 3, 12) || ((y == 6 || y == 8) && (6..=9).contains(&x)),
        SPTR_FOLDER => outline(x, y, 2, 13, 3, 10)
            || (y == 12 && (2..=6).contains(&x)) || ((x == 2 || x == 6) && y == 11),
        SPTR_MULTFILE => outline(x, y, 3, 10, 3, 11) || (y == 13 && (5..=12).contains(&x))
            || (x == 12 && (5..=13).contains(&y)),
        SPTR_PROGRAM => outline(x, y, 3, 12, 4, 11) || (y == 2 && (5..=10).contains(&x))
            || ((x == 6 || x == 9) && y == 3),
        _ => false,
    }
}
