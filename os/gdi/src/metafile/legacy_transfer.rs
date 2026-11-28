use super::legacy::{signed, word, Error};
use super::transfers::{BlitBitmap, BlitRecord};
use crate::context::Size;
use crate::{Rect, Rop3};

pub(super) const BIT_BLT: u16 = 0x0922;
pub(super) const STRETCH_BLT: u16 = 0x0b23;

/// An OEM transfer with a bitmap snapshot or the playback DC as its source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Transfer<'a> {
    pub destination: Rect,
    pub source: Rect,
    pub rop: Rop3,
    bitmap: Option<Bitmap<'a>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Bitmap<'a> {
    size: Size,
    stride: usize,
    planes: u8,
    rows: &'a [u8],
}

impl<'a> Transfer<'a> {
    pub(super) fn parse(opcode: u16, payload: &'a [u8]) -> Result<Self, Error> {
        // GDI.EXE seg13:04d2 picks the playback DC when record words minus
        // one equal the high byte of the opcode. The other branch reads its
        // bitmap header at record +0x14 (BitBlt) or +0x18 (StretchBlt).
        let fields = if opcode == BIT_BLT { 16 } else { 20 };
        let (prefix, bitmap) = payload
            .split_at_checked(fields)
            .ok_or(Error::InvalidCommandLength)?;
        let rop = u32::from(word(prefix, 0)) | u32::from(word(prefix, 2)) << 16;
        let rop = Rop3::new(rop).map_err(|_| Error::InvalidRasterOperation)?;
        let get = |offset| signed(prefix, offset);
        let (destination, source) = if opcode == BIT_BLT {
            (
                rect(get(14), get(12), get(10), get(8)),
                rect(get(6), get(4), get(10), get(8)),
            )
        } else {
            (
                rect(get(18), get(16), get(14), get(12)),
                stretch_source_rect(get(10), get(8), get(6), get(4)),
            )
        };
        let bitmap = if bitmap.is_empty() {
            None
        } else {
            Some(Bitmap::parse(bitmap)?)
        };
        Ok(Self {
            destination,
            source,
            rop,
            bitmap,
        })
    }

    pub(super) fn record(self) -> BlitRecord<'a> {
        if let Some(bitmap) = self.bitmap {
            let source = BlitBitmap::from_planes(
                self.source,
                bitmap.size,
                bitmap.rows,
                bitmap.stride,
                bitmap.planes,
            );
            BlitRecord::from_bitmap(self.destination, self.rop, source)
        } else {
            BlitRecord::from_destination(self.destination, self.source, self.rop)
        }
    }
}

impl<'a> Bitmap<'a> {
    fn parse(data: &'a [u8]) -> Result<Self, Error> {
        let (header, data) = data
            .split_at_checked(10)
            .ok_or(Error::InvalidRasterBitmap)?;
        let (width, height) = (signed(header, 2), signed(header, 4));
        let stride = usize::from(word(header, 6));
        let planes = header[8];
        if word(header, 0) != 0
            || width <= 0
            || height <= 0
            || !matches!(planes, 1 | 3)
            || header[9] != 1
            || stride != (width as usize).div_ceil(16) * 2
        {
            return Err(Error::InvalidRasterBitmap);
        }
        // The OEM writer can append bytes beyond the pixels. CreateBitmap at
        // seg13:0587 reads stride * height per plane. EGAHIRES.DRV Pixel uses
        // that plane length to reach green and blue after the red plane.
        let rows = data
            .get(..stride * height as usize * usize::from(planes))
            .ok_or(Error::InvalidRasterBitmap)?;
        Ok(Self {
            size: Size { width, height },
            stride,
            planes,
            rows,
        })
    }
}

fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    Rect::new(x, y, x + width, y + height)
}

fn stretch_source_rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
    // The OEM reverse reader starts at the supplied source pixel. The native
    // signed rectangle starts at the exclusive high edge in that direction.
    rect(
        x + i32::from(width < 0),
        y + i32::from(height < 0),
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metafile::{legacy::Metafile, LegacyPlaybackError};
    use crate::{ColorRef, Gdi};

    #[test]
    fn replays_oem_signed_stretch_with_the_same_reduction_and_phase_as_direct_output() {
        let mut signed = *include_bytes!("../../tests/fixtures/win101-oem-signed-stretch.met");
        let mut pixels = [0; 14];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(16, 7, 1, 1, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let used = signed.len();
        let handle = gdi.get_metafile(&mut signed, used).unwrap();
        gdi.play_metafile(dc, handle).unwrap();
        let mut packed = [0; 14];
        gdi.get_bitmap_bits(bitmap, &mut packed).unwrap();
        let masks = include_bytes!("../../tests/fixtures/win101-oem-stretch-phase.bin");
        assert_eq!(&packed, &masks[140..154]);
    }

    // Both bitmap records come from GDI.EXE on Windows 1.01 CompuData OEM.
    // Keep the recorded sizes and zero the unused bytes after their DDB rows.
    const TRANSFERS: &[u8; 208] = include_bytes!("../../tests/fixtures/win101-oem-transfer.met");

    #[test]
    fn plays_oem_bitblt_and_stretchblt_from_their_packed_mono_bitmaps() {
        let mut file = *TRANSFERS;
        let mut pixels = [0x123456; 16 * 8];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(16, 8, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let text = ColorRef::from_raw(0x1010);
        let background = ColorRef::from_raw(0x121212);
        gdi.set_text_color(dc, text).unwrap();
        gdi.set_background_color(dc, background).unwrap();
        let handle = gdi.get_metafile(&mut file, TRANSFERS.len()).unwrap();
        gdi.play_metafile(dc, handle).unwrap();
        for (offset, &pixel) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
            let (x, y) = (offset % 16, offset / 16);
            let ink = if (1..5).contains(&x) && (2..5).contains(&y) {
                (x + y) % 2 == 0
            } else if (6..14).contains(&x) && (2..6).contains(&y) {
                ((x - 6) / 2 + (y - 2) / 2) % 2 == 0
            } else {
                assert_eq!(
                    pixel, 0x123456,
                    "pixel outside the OEM transfer at ({x}, {y})"
                );
                continue;
            };
            assert_eq!(
                pixel,
                if ink { background.raw() } else { text.raw() },
                "OEM transfer at ({x}, {y})"
            );
        }
    }

    #[test]
    fn validates_an_embedded_bitmap_before_any_earlier_record_paints() {
        let mut file = *TRANSFERS;
        let second = 14 + 47 * 2;
        let height = second + 4 + 20 + 4;
        file[height..height + 2].copy_from_slice(&64u16.to_le_bytes());
        let mut pixels = [0; 16 * 8];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(16, 8, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let metafile = Metafile::parse(&file).unwrap();
        assert_eq!(
            gdi.play_legacy_metafile(dc, metafile),
            Err(LegacyPlaybackError::Malformed(Error::InvalidRasterBitmap))
        );
        assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), [0; 16 * 8]);
    }

    #[test]
    fn plays_oem_ega_bitmaps_as_three_consecutive_color_planes() {
        // Each plane has two rows of two bytes. The second byte in each row
        // is padding. Plane order follows EGAHIRES.DRV Pixel at 1751:18AF.
        let mut stream = *include_bytes!("../../tests/fixtures/win101-ega-transfer.met");
        let mut rgb = [0; 18 * 4];
        let mut mono = [0; 18 * 4];
        let mut gdi = Gdi::new();
        let image = Metafile::parse(&stream).unwrap();
        let colors = [
            [0xff, 0xff00, 0xff0000, 0xffff, 0xffffff],
            [0xffff00, 0xff00ff, 0xffff, 0, 0],
        ];
        for (depth, pixels) in [(32, &mut rgb[..]), (1, &mut mono[..])] {
            let info = crate::BitmapInfo::new(18, 4, depth).unwrap();
            let bitmap = gdi.create_bitmap_indirect(info, None, pixels).unwrap();
            let dc = gdi.create_compatible_dc().unwrap();
            gdi.select_bitmap(dc, bitmap).unwrap();
            gdi.play_legacy_metafile(dc, image).unwrap();
            for (index, &actual) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
                let (x, y) = (index % 18, index / 18);
                let rgb = match (x, y) {
                    (1..=5, 1..=2) => colors[y - 1][x - 1],
                    (7..=16, 1..=2) => colors[y - 1][(x - 7) / 2],
                    _ => 0,
                };
                let expected = if depth == 1 && rgb != ColorRef::WHITE.raw() {
                    ColorRef::BLACK.raw()
                } else {
                    rgb
                };
                assert_eq!(actual, expected, "depth {depth}, pixel ({x}, {y})");
            }
        }

        // Changing the header to require more rows makes the very last plane
        // incomplete. The record itself still has a valid size and framing.
        stream[84..86].copy_from_slice(&3u16.to_le_bytes());
        let image = Metafile::parse(&stream).unwrap();
        assert!(matches!(
            image.records().last().unwrap().command(),
            Err(Error::InvalidRasterBitmap)
        ));
    }

    #[test]
    fn restores_oem_colors_and_stretch_mode_before_reducing_a_monochrome_bitmap() {
        let mut file = [0; 230];
        let second = 14 + 47 * 2;
        let words: [u16; 11] = [4, 0x0201, 0x0010, 0, 4, 0x0209, 0x0020, 0, 3, 0x0107, 2];
        file[..second].copy_from_slice(&TRANSFERS[..second]);
        for (bytes, word) in file[second..second + 22].chunks_exact_mut(2).zip(words) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        let start = second + 22;
        file[start..].copy_from_slice(&TRANSFERS[second..]);
        for offset in [12, 14] {
            file[start + 4 + offset..start + 6 + offset].copy_from_slice(&1u16.to_le_bytes());
        }
        file[6..8].copy_from_slice(&110u16.to_le_bytes());
        let mut pixels = [0; 16 * 8];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(16, 8, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.play_legacy_metafile(dc, Metafile::parse(&file).unwrap())
            .unwrap();
        assert_eq!(
            gdi.get_pixel(dc, crate::Point::new(6, 2)),
            Ok(ColorRef::from_raw(0x0010))
        );
        assert_eq!(
            gdi.get_pixel(dc, crate::Point::new(7, 2)),
            Ok(ColorRef::BLACK)
        );
    }

    #[test]
    fn reads_compact_self_transfers_and_uses_playback_scratch_for_aliasing() {
        // Layout reconstructed from the OEM reader at seg13:04d2. The compact
        // records have 10 and 12 words, including their two-word headers.
        let words: [u16; 31] = [
            2,
            5,
            0,
            26,
            0,
            12,
            0,
            10,
            BIT_BLT,
            0x0020,
            0x00cc,
            0,
            0,
            1,
            2,
            0,
            4,
            12,
            STRETCH_BLT,
            0x0020,
            0x00cc,
            1,
            2,
            0,
            0,
            1,
            4,
            0,
            1,
            2,
            0,
        ];
        let mut file = [0; 62];
        for (bytes, word) in file.chunks_exact_mut(2).zip(words) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        let mut pixels = [1, 2, 3, 4, 5, 6];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(6, 1, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let handle = gdi.get_metafile(&mut file, 62).unwrap();
        assert_eq!(
            gdi.play_metafile(dc, handle),
            Err(crate::Error::ScratchTooSmall)
        );
        assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), [1, 2, 3, 4, 1, 2]);
        gdi.play_metafile_with_scratch(dc, handle, &mut [0; 2])
            .unwrap();
        assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), [1, 1, 1, 2, 2, 2]);
    }
}
