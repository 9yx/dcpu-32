use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo}, Gpi, Point, Rect};

mod system;
pub use system::*;

pub const DP_NORMAL: u32 = 0;
pub const DP_HALFTONED: u32 = 1;
pub const DP_INVERTED: u32 = 2;

const MAX_SIDE: usize = 64;
const MASK_BYTES: usize = MAX_SIDE * MAX_SIDE / 8;

/// Owned AND and XOR masks in bottom-up order.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PointerImage {
    size: Point,
    masks: [u8; MASK_BYTES * 2],
    pub hotspot: Point,
    pub pointer_size: bool,
}

impl Default for PointerImage {
    fn default() -> Self {
        Self { size: Point::default(), masks: [0; MASK_BYTES * 2], hotspot: Point::default(), pointer_size: false }
    }
}

fn stride(width: usize) -> usize {
    width.div_ceil(32) * 4
}

/// A borrowed monochrome RT_POINTER resource from an OS/2 NE module.
pub struct PointerResource<'a> {
    info: BitmapInfo,
    xor: &'a [u8],
    and: &'a [u8],
    hotspot: Point,
    pub pointer_size: bool,
}

impl<'a> PointerResource<'a> {
    pub fn from_module(file: &'a [u8], id: u16) -> Option<Self> {
        let data = dcpu32_ne_resources::os2::resource(file, 1, id).ok()??;
        Self::parse(data)
    }

    fn parse(data: &'a [u8]) -> Option<Self> {
        let word = |at| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
        let dword = |at| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
        let pointer_size = match data.get(..2)? {
            b"IC" => false,
            b"PT" => true,
            _ => return None,
        };
        let hotspot = Point::new(i32::from(word(6)? as i16), i32::from(word(8)? as i16));
        let offset = usize::try_from(dword(10)?).ok()?;
        // Build 4.99 resources exist with and without the cbFix field.
        let dimensions = if dword(14)? == 12 { 18 } else { 14 };
        let (width, height) = (word(dimensions)?, word(dimensions + 2)?);
        if width == 0 || height == 0 || height % 2 != 0
            || word(dimensions + 4)? != 1 || word(dimensions + 6)? != 1
            || offset < dimensions + 8 + 6
        {
            return None;
        }
        let bytes = stride(usize::from(width)) * usize::from(height / 2);
        let (xor, remainder) = data.get(offset..)?.split_at_checked(bytes)?;
        let and = remainder.get(..bytes)?;
        let info = BitmapInfo { width, height, bits: 1 };
        Some(Self { info, xor, and, hotspot, pointer_size })
    }

    pub fn image(&self, size: Point) -> Option<PointerImage> {
        PointerImage::from_masks(self.info, [self.and, self.xor], size, self.hotspot, self.pointer_size)
    }
}

impl PointerImage {
    pub fn from_bitmap(bitmap: &Bitmap<'_>, size: Point, hotspot: Point, pointer_size: bool) -> Option<Self> {
        let info = bitmap.parameters();
        let (source, row_bytes) = bitmap.monochrome_rows()?;
        if info.height % 2 != 0 { return None; }
        let (and, xor) = source.split_at(row_bytes * usize::from(info.height / 2));
        Self::from_masks(info, [and, xor], size, hotspot, pointer_size)
    }

    fn from_masks(info: BitmapInfo, masks: [&[u8]; 2], size: Point, hotspot: Point, pointer_size: bool) -> Option<Self> {
        if !(1..=MAX_SIDE as i32).contains(&size.x) || !(1..=MAX_SIDE as i32).contains(&size.y) {
            return None;
        }
        let mut image = Self { size, hotspot, pointer_size, ..Self::default() };
        let (width, height) = (size.x as usize, size.y as usize);
        let source_height = usize::from(info.height / 2);
        let source_stride = stride(usize::from(info.width));
        let row_bytes = stride(width);
        for (source, output) in masks.into_iter().zip(image.masks.chunks_exact_mut(row_bytes * height)) {
            for y in 0..height {
                let source_y = y * source_height / height;
                for x in 0..width {
                    let source_x = x * usize::from(info.width) / width;
                    if source[source_y * source_stride + source_x / 8] & (0x80 >> (source_x % 8)) != 0 {
                        output[y * row_bytes + x / 8] |= 0x80 >> (x % 8);
                    }
                }
            }
        }
        Some(image)
    }

    /// Borrow the two scaled masks as a GPI bitmap, with AND in the bottom half.
    pub fn bitmap(&self) -> Option<Bitmap<'_>> {
        let info = BitmapInfo { width: self.size.x as u16, height: self.size.y as u16 * 2, bits: 1 };
        Bitmap::new(info, &[], &self.masks).ok()
    }

    pub fn draw(&self, ps: &mut Gpi<'_>, at: Point, flags: u32) -> bool {
        let Some(right) = at.x.checked_add(self.size.x) else { return false; };
        let Some(top) = at.y.checked_add(self.size.y) else { return false; };
        self.draw_in(ps, Rect::new(at.x, at.y, right, top), flags)
    }

    pub fn draw_in(&self, ps: &mut Gpi<'_>, bounds: Rect, flags: u32) -> bool {
        let (width, height) = (bounds.width(), bounds.height());
        if self.size.x == 0 || !(1..=MAX_SIDE as i32).contains(&width) || !(1..=MAX_SIDE as i32).contains(&height)
            || flags & !(DP_HALFTONED | DP_INVERTED) != 0
        {
            return false;
        }
        let row_bytes = stride(self.size.x as usize);
        let xor_base = row_bytes * self.size.y as usize;
        ps.draw_device_mask(bounds, |pel| {
            let x = ((pel.x - bounds.left) * self.size.x / width) as usize;
            let y = ((pel.y - bounds.bottom) * self.size.y / height) as usize;
            let index = y * row_bytes + x / 8;
            let bit = 0x80 >> (x % 8);
            let and = self.masks[index] & bit != 0;
            let xor = self.masks[xor_base + index] & bit != 0;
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
    use dcpu32_gpi::Rgb;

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

    #[test]
    fn reads_both_os2_pointer_headers_and_reorders_the_resource_masks() {
        for header in [b"PT".as_slice(), b"IC".as_slice()] {
            for extended in [false, true] {
                let dimensions = if extended { 18 } else { 14 };
                let bits = dimensions + 14;
                let mut resource = [0; 40];
                resource[..2].copy_from_slice(header);
                resource[6..10].copy_from_slice(&[1, 0, 2, 0]);
                resource[10..14].copy_from_slice(&(bits as u32).to_le_bytes());
                if extended { resource[14] = 12; }
                resource[dimensions..dimensions + 8].copy_from_slice(&[4, 0, 2, 0, 1, 0, 1, 0]);
                resource[bits] = 0x50;
                resource[bits + 4] = 0x30;
                let pointer = PointerResource::parse(&resource[..bits + 8]).unwrap();
                let image = pointer.image(Point::new(4, 1)).unwrap();
                assert_eq!(image.pointer_size, header == b"PT");
                assert_eq!(image.hotspot, Point::new(1, 2));
                let bitmap = image.bitmap().unwrap();
                assert_eq!(bitmap.monochrome_rows(), Some((&[0x30, 0, 0, 0, 0x50, 0, 0, 0][..], 4)));
                assert!(PointerResource::parse(&resource[..bits + 7]).is_none());
                resource[10..14].copy_from_slice(&6u32.to_le_bytes());
                assert!(PointerResource::parse(&resource).is_none());
            }
        }
    }
}
