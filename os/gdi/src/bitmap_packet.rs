use crate::{BitmapHandle, BitmapInfo, Error, Gdi, Object};

const SIGNATURE: &[u8; 4] = b"D32B";
const HEADER_BYTES: usize = SIGNATURE.len() + 6 * 4;

/// Validate the device bitmap metadata and borrow exactly its packed pixels.
pub fn decode_bitmap_packet(packet: &[u8]) -> Result<(BitmapInfo, &[u8]), Error> {
    let (header, pixels) = packet.split_at_checked(HEADER_BYTES).ok_or(Error::InvalidParameter)?;
    if &header[..SIGNATURE.len()] != SIGNATURE {
        return Err(Error::InvalidParameter);
    }
    let [bitmap_type, width, height, width_bytes, planes, bits_per_pixel] = core::array::from_fn(|i| {
        let start = SIGNATURE.len() + i * 4;
        u32::from_le_bytes(header[start..start + 4].try_into().unwrap())
    });
    let info = BitmapInfo { bitmap_type, width, height, width_bytes, planes, bits_per_pixel };
    info.validate_packed()?;
    if info.packed_len()? != pixels.len() {
        return Err(Error::InvalidParameter);
    }
    Ok((info, pixels))
}

impl Gdi<'_> {
    /// Copy a bitmap's metadata and packed bytes without taking its handle.
    pub fn encode_bitmap_packet<'a>(
        &self, bitmap: BitmapHandle, output: &'a mut [u8],
    ) -> Result<&'a [u8], Error> {
        let info = self.bitmap_info(bitmap)?;
        let length = HEADER_BYTES.checked_add(info.packed_len()?).ok_or(Error::Overflow)?;
        let packet = output.get_mut(..length).ok_or(Error::ScratchTooSmall)?;
        let (header, pixels) = packet.split_at_mut(HEADER_BYTES);
        header[..SIGNATURE.len()].copy_from_slice(SIGNATURE);
        self.get_object_bytes(Object::Bitmap(bitmap), &mut header[SIGNATURE.len()..])?;
        self.get_bitmap_bits(bitmap, pixels)?;
        Ok(packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorRef, Point, Rect};

    #[test]
    fn bitmap_packets_copy_pixels_between_arenas_without_a_source_handle() {
        let colors = [ColorRef::rgb(255, 0, 0), ColorRef::rgb(0, 255, 0), ColorRef::rgb(0, 0, 255)];
        let mut pixels = colors.map(ColorRef::raw);
        let mut color_packet = [0; 64];
        let mut mono_packet = [0; 64];
        let mut mono_bits = [0x80, 0x7e];
        let (color_len, mono_len) = {
            let mut source = Gdi::new();
            let color = source.create_bitmap(3, 1, &mut pixels).unwrap();
            let info = BitmapInfo::with_format(2, 1, 1, 1).unwrap();
            let mono = source.create_packed_bitmap_indirect(info, &mut mono_bits).unwrap();
            (
                source.encode_bitmap_packet(color, &mut color_packet).unwrap().len(),
                source.encode_bitmap_packet(mono, &mut mono_packet).unwrap().len(),
            )
        };
        let (info, bits) = decode_bitmap_packet(&mono_packet[..mono_len]).unwrap();
        assert_eq!((info.width, info.height, info.width_bytes), (2, 1, 2));
        assert_eq!(bits, &[0x80, 0x7e]);
        assert_eq!(&color_packet[..4], b"D32B");

        let mut dest_pixels = [0; 4];
        let mut dest = Gdi::new();
        let dc = dest.create_compatible_dc().unwrap();
        let bitmap = dest.create_bitmap(2, 2, &mut dest_pixels).unwrap();
        dest.select_bitmap(dc, bitmap).unwrap();
        dest.copy_bitmap_packet(dc, Rect::new(0, 0, 2, 1), &color_packet[..color_len]).unwrap();
        dest.copy_bitmap_packet(dc, Rect::new(0, 1, 2, 2), &mono_packet[..mono_len]).unwrap();
        for (x, expected) in [(0, colors[0]), (1, colors[1])] {
            assert_eq!(dest.get_pixel(dc, Point::new(x, 0)), Ok(expected));
        }
        assert_eq!(dest.get_pixel(dc, Point::new(0, 1)), Ok(ColorRef::WHITE));
        assert_eq!(dest.get_pixel(dc, Point::new(1, 1)), Ok(ColorRef::BLACK));
        assert_eq!(
            dest.copy_bitmap_packet(dc, Rect::new(0, 0, 2, 1), &color_packet[..color_len - 1]),
            Err(Error::InvalidParameter),
        );
        assert_eq!(dest.get_pixel(dc, Point::new(0, 0)), Ok(colors[0]));
    }
}
