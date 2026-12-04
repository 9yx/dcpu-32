use dcpu32_gdi::{BitmapInfo, DcHandle, Gdi};
use dcpu32_ne_resources::{Resource, ResourceKey};

use crate::{Error, Point, Rect};

const HEADER_BYTES: usize = 14;
const MAX_SIDE: u32 = 64;
const MAX_MASK_BYTES: usize = 512;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct MaskedImage {
    info: BitmapInfo,
    and_mask: [u8; MAX_MASK_BYTES],
    xor_mask: [u8; MAX_MASK_BYTES],
    resource: Option<ResourceKey>,
}

impl MaskedImage {
    pub(crate) fn parse(
        resource: Resource<'_>,
        marker: u8,
        reduce: bool,
    ) -> Result<(Self, Point), Error> {
        let key = resource.key();
        let data = resource.data().map_err(|_| Error::InvalidResource)?;
        let (header, data) = data
            .split_at_checked(HEADER_BYTES)
            .ok_or(Error::InvalidResource)?;
        if header[0] != marker {
            return Err(Error::InvalidResource);
        }
        let word = |index| u32::from(u16::from_le_bytes([header[index], header[index + 1]]));
        let (width, height, stride) = (word(6), word(8), word(10));
        let source = BitmapInfo::new(width, height, 1).map_err(|_| Error::InvalidResource)?;
        if width > MAX_SIDE
            || height > MAX_SIDE
            || stride < source.width_bytes
            || stride & 1 != 0
        {
            return Err(Error::InvalidResource);
        }
        let length = (stride * height) as usize;
        if length > MAX_MASK_BYTES {
            return Err(Error::InvalidResource);
        }
        let and_mask = data.get(..length).ok_or(Error::InvalidResource)?;
        let xor_mask = data.get(length..length * 2).ok_or(Error::InvalidResource)?;
        let divisor = if header[1] != 0 && reduce { 2 } else { 1 };
        let hotspot = Point::new((word(2) / divisor) as i32, (word(4) / divisor) as i32);
        let mut image = Self {
            info: source,
            and_mask: [0; MAX_MASK_BYTES],
            xor_mask: [0; MAX_MASK_BYTES],
            resource: key,
        };
        if divisor == 1 {
            image.info.width_bytes = stride;
            image.and_mask[..length].copy_from_slice(and_mask);
            image.xor_mask[..length].copy_from_slice(xor_mask);
        } else {
            image.info = BitmapInfo::new(width / divisor, height / divisor, 1)
                .map_err(|_| Error::InvalidResource)?;
            for (input, output) in [
                (and_mask, &mut image.and_mask),
                (xor_mask, &mut image.xor_mask),
            ] {
                compress_mask(input, stride as usize, output, image.info);
            }
        }
        Ok((image, hotspot))
    }

    pub(crate) fn draw(
        &self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        bounds: Rect,
    ) -> Result<(), dcpu32_gdi::Error> {
        gdi.draw_masked_bitmap(dc, bounds, self.info, &self.and_mask, &self.xor_mask)
    }

    pub(crate) fn dimensions(&self) -> Point {
        Point::new(self.info.width as i32, self.info.height as i32)
    }

    pub(crate) fn bounds_at(&self, at: Point) -> Option<Rect> {
        let size = self.dimensions();
        Some(Rect::new(
            at.x,
            at.y,
            at.x.checked_add(size.x)?,
            at.y.checked_add(size.y)?,
        ))
    }

    pub(crate) fn composite_bit(&self, x: usize, y: usize, background: bool) -> bool {
        let byte = y * self.info.width_bytes as usize + x / 8;
        let bit = 0x80 >> (x % 8);
        (background && self.and_mask[byte] & bit != 0) ^ (self.xor_mask[byte] & bit != 0)
    }
}

fn compress_mask(input: &[u8], stride: usize, output: &mut [u8], info: BitmapInfo) {
    // CDMAGDA reduces each pair of columns and then each pair of rows with AND.
    for y in 0..info.height as usize {
        for x in 0..info.width as usize {
            let source = y * 2 * stride + x / 4;
            let pair = 0xc0 >> ((x % 4) * 2);
            if input[source] & input[source + stride] & pair == pair {
                output[y * info.width_bytes as usize + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
}
