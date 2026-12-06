use dcpu32_gpi::{bitmap::Bitmap, Gpi, Point, Rect};

pub const DP_NORMAL: u32 = 0;
pub const DP_HALFTONED: u32 = 1;
pub const DP_INVERTED: u32 = 2;

const MAX_SIDE: usize = 64;
const MASK_BYTES: usize = MAX_SIDE * MAX_SIDE / 8;

/// Owned AND and XOR masks in bottom-up order.
#[derive(Clone, Copy)]
pub struct PointerImage {
    size: Point,
    masks: [[u8; MASK_BYTES]; 2],
    pub hotspot: Point,
    pub pointer_size: bool,
}

impl PointerImage {
    pub fn from_bitmap(bitmap: &Bitmap<'_>, size: Point, hotspot: Point, pointer_size: bool) -> Option<Self> {
        let info = bitmap.parameters();
        let (source, stride) = bitmap.monochrome_rows()?;
        if info.height % 2 != 0
            || !(1..=MAX_SIDE as i32).contains(&size.x)
            || !(1..=MAX_SIDE as i32).contains(&size.y)
        {
            return None;
        }
        let mut image = Self { size, masks: [[0; MASK_BYTES]; 2], hotspot, pointer_size };
        let (width, height) = (size.x as usize, size.y as usize);
        let source_height = usize::from(info.height / 2);
        let row_bytes = width.div_ceil(8);
        for (half, output) in image.masks.iter_mut().enumerate() {
            for y in 0..height {
                let source_y = y * source_height / height + half * source_height;
                for x in 0..width {
                    let source_x = x * usize::from(info.width) / width;
                    if source[source_y * stride + source_x / 8] & (0x80 >> (source_x % 8)) != 0 {
                        output[y * row_bytes + x / 8] |= 0x80 >> (x % 8);
                    }
                }
            }
        }
        Some(image)
    }

    pub fn draw(&self, ps: &mut Gpi<'_>, at: Point, flags: u32) -> bool {
        let Some(right) = at.x.checked_add(self.size.x) else { return false; };
        let Some(top) = at.y.checked_add(self.size.y) else { return false; };
        self.draw_in(ps, Rect::new(at.x, at.y, right, top), flags)
    }

    pub fn draw_in(&self, ps: &mut Gpi<'_>, bounds: Rect, flags: u32) -> bool {
        let (width, height) = (bounds.width(), bounds.height());
        if !(1..=MAX_SIDE as i32).contains(&width) || !(1..=MAX_SIDE as i32).contains(&height)
            || flags & !(DP_HALFTONED | DP_INVERTED) != 0
        {
            return false;
        }
        let row_bytes = (self.size.x as usize).div_ceil(8);
        ps.draw_device_mask(bounds, |pel| {
            let x = ((pel.x - bounds.left) * self.size.x / width) as usize;
            let y = ((pel.y - bounds.bottom) * self.size.y / height) as usize;
            let index = y * row_bytes + x / 8;
            let bit = 0x80 >> (x % 8);
            let and = self.masks[0][index] & bit != 0;
            let xor = self.masks[1][index] & bit != 0;
            if and {
                (true, xor)
            } else {
                let white = xor ^ (flags & DP_INVERTED != 0);
                (false, white || flags & DP_HALFTONED != 0 && (x ^ y) & 1 != 0)
            }
        }).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32_gpi::{bitmap::BitmapInfo, Rgb};

    #[test]
    fn masks_are_owned_scaled_and_composited_against_the_destination() {
        let image = {
            let bitmap = Bitmap::new(BitmapInfo { width: 4, height: 2, bits: 1 }, &[],
                &[0x30, 0, 0, 0, 0x50, 0, 0, 0]).unwrap();
            PointerImage::from_bitmap(&bitmap, Point::new(8, 2), Point::new(2, 1), true).unwrap()
        };
        assert_eq!(image.hotspot, Point::new(2, 1));
        assert!(image.pointer_size);
        let palette = [Rgb::new(0, 0, 0), Rgb::new(255, 0, 0), Rgb::new(0, 255, 255), Rgb::new(255, 255, 255)];
        let mut pixels = [1; 16];
        let mut ps = Gpi::new(&mut pixels, 8, 2, &palette).unwrap();
        assert!(!image.draw(&mut ps, Point::new(0, 0), 0x80));
        assert!(image.draw(&mut ps, Point::new(0, 0), DP_NORMAL));
        let row = [0, 0, 3, 3, 1, 1, 2, 2];
        assert_eq!(&pixels[..8], &row);
        assert_eq!(&pixels[8..], &row);
    }

    #[test]
    fn rejects_an_odd_height_or_color_bitmap() {
        for (height, bits) in [(1, 1), (2, 24)] {
            let bitmap = Bitmap::new(BitmapInfo { width: 1, height, bits }, &[], &[0; 8]).unwrap();
            assert!(PointerImage::from_bitmap(&bitmap, Point::new(32, 32), Point::default(), false).is_none());
        }
    }
}
