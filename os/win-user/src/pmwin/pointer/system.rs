use dcpu32_gpi::{bitmap::BitmapInfo, pointer::{arrow_mask, ARROW_HOTSPOT, ARROW_SIDE}, Point};

use super::PointerImage;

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

const SIDE: i32 = ARROW_SIDE;

/// Whether this desktop resource uses the pointer or icon dimensions.
pub fn system_pointer_size(id: i16) -> Option<bool> {
    match id {
        SPTR_ARROW..=SPTR_SIZENS | SPTR_ILLEGAL..=SPTR_PROGRAM => Some(true),
        SPTR_APPICON..=SPTR_ICONWARNING => Some(false),
        _ => None,
    }
}

impl PointerImage {
    pub fn from_system(id: i16, size: Point) -> Option<Self> {
        let pointer_size = system_pointer_size(id)?;
        let hotspot = match id {
            SPTR_ARROW => ARROW_HOTSPOT,
            _ if pointer_size => Point::new(8, 8),
            _ => Point::new(0, 0),
        };
        let mut and = [255; SIDE as usize * 4];
        let mut xor = [0; SIDE as usize * 4];
        for y in 0..SIDE {
            for x in 0..SIDE {
                let (keep, flip) = if id == SPTR_ARROW {
                    arrow_mask(x, y)
                } else {
                    let ink = glyph(id, x, y);
                    let edge = !ink && [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
                        .into_iter().any(|(x, y)| glyph(id, x, y));
                    (!ink && !edge, edge)
                };
                let byte = y as usize * 4 + x as usize / 8;
                let bit = 0x80 >> (x % 8);
                if !keep { and[byte] &= !bit; }
                if flip { xor[byte] |= bit; }
            }
        }
        let info = BitmapInfo { width: SIDE as u16, height: (SIDE * 2) as u16, bits: 1 };
        let hotspot = Point::new(hotspot.x.checked_mul(size.x)? / SIDE, hotspot.y.checked_mul(size.y)? / SIDE);
        Self::from_masks(info, [&and, &xor], size, hotspot, pointer_size)
    }
}

fn outline(x: i32, y: i32, left: i32, right: i32, bottom: i32, top: i32) -> bool {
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

fn glyph(id: i16, x: i32, y: i32) -> bool {
    if !(0..SIDE).contains(&x) || !(0..SIDE).contains(&y) { return false; }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_shapes_have_distinct_masks_and_valid_hotspots() {
        let mut previous = [[0; 256]; 19];
        let ids = (SPTR_ARROW..=SPTR_ICONWARNING).chain(SPTR_ILLEGAL..=SPTR_PROGRAM);
        for (index, id) in ids.enumerate() {
            let image = PointerImage::from_system(id, Point::new(32, 32)).unwrap();
            assert_eq!(image.pointer_size, id < SPTR_APPICON || id >= SPTR_ILLEGAL);
            assert!((0..32).contains(&image.hotspot.x) && (0..32).contains(&image.hotspot.y));
            let bitmap = image.bitmap().unwrap();
            let (masks, stride) = bitmap.monochrome_rows().unwrap();
            assert_eq!(stride, 4);
            assert!(masks[..128].iter().any(|&byte| byte != 255));
            assert!(masks[128..].iter().any(|&byte| byte != 0));
            assert!(previous[..index].iter().all(|other| other != masks));
            previous[index].copy_from_slice(masks);
        }
        assert!(PointerImage::from_system(15, Point::new(32, 32)).is_none());
        assert!(PointerImage::from_system(SPTR_ARROW, Point::new(i32::MAX, 32)).is_none());
    }
}
