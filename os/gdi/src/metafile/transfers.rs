use super::native::read_word;
use crate::context::Size;
use crate::surface::{Planar, RasterColors, ReadPixels};
use crate::{ColorRef, DcHandle, Error, Gdi, Point, Rect, Rop3};

pub(super) const TRANSFER: u32 = 0x10005;
pub(super) const PREFIX_WORDS: usize = 12;

#[derive(Clone, Copy)]
pub(crate) struct BlitRecord<'a> {
    destination: Rect,
    source: Rect,
    rop: Rop3,
    bitmap: Option<BlitBitmap<'a>>,
}

#[derive(Clone, Copy)]
pub(crate) struct BlitBitmap<'a> {
    pub(crate) rect: Rect,
    pub(crate) inside: Rect,
    pub(crate) colors: RasterColors,
    pub(crate) background: ColorRef,
    size: Size,
    pixels: Pixels<'a>,
}

#[derive(Clone, Copy)]
enum Pixels<'a> {
    Surface(ReadPixels<'a>),
    Packed(&'a [u8]),
}

impl<'a> BlitBitmap<'a> {
    pub(super) fn from_planes(
        rect: Rect,
        size: Size,
        bytes: &'a [u8],
        stride: usize,
        planes: u8,
    ) -> Self {
        let layout = Planar::new(
            size.width as usize,
            size.height as usize,
            stride,
            planes == 3,
        );
        Self::capture(
            rect,
            size,
            RasterColors::for_format(u32::from(planes), 1),
            ColorRef::WHITE,
            ReadPixels::Planes(layout, bytes),
        )
    }

    pub(crate) fn capture(
        rect: Rect,
        size: Size,
        colors: RasterColors,
        background: ColorRef,
        pixels: ReadPixels<'a>,
    ) -> Self {
        Self {
            rect,
            inside: rect.normalized().intersection(size.bounds()),
            colors,
            background,
            size,
            pixels: Pixels::Surface(pixels),
        }
    }

    pub(crate) fn pixel(self, point: Point) -> u32 {
        match self.pixels {
            Pixels::Surface(pixels) => pixels.read(self.size.unchecked_index(point)),
            Pixels::Packed(bytes) => {
                let width = self.inside.left.abs_diff(self.inside.right) as usize;
                let index = (point.y - self.inside.top) as usize * width
                    + (point.x - self.inside.left) as usize;
                u32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap())
            }
        }
    }

    fn byte_len(self) -> Result<usize, Error> {
        usize::try_from(self.inside.area())
            .ok()
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(Error::Overflow)
    }
}

impl<'a> BlitRecord<'a> {
    pub(crate) fn from_bitmap(destination: Rect, rop: Rop3, bitmap: BlitBitmap<'a>) -> Self {
        Self {
            destination,
            source: bitmap.rect,
            rop,
            bitmap: Some(bitmap),
        }
    }

    pub(crate) fn from_destination(destination: Rect, source: Rect, rop: Rop3) -> Self {
        Self {
            destination,
            source,
            rop,
            bitmap: None,
        }
    }

    pub(super) fn words(self) -> [u32; PREFIX_WORDS] {
        let (format, width, height) = self.bitmap.map_or((0, 0, 0), |bitmap| {
            let format = match bitmap.colors {
                RasterColors::Rgb => 1,
                RasterColors::Monochrome => 2,
                RasterColors::Ega => 3,
            };
            // Existing records leave the upper three bytes at zero, corresponding
            // to the source DC's default white background.
            let background = if bitmap.colors == RasterColors::Monochrome {
                ColorRef::WHITE
            } else {
                bitmap.background
            };
            (
                format | ((background.raw() ^ ColorRef::WHITE.raw()) << 8),
                bitmap.size.width as u32,
                bitmap.size.height as u32,
            )
        });
        [
            self.destination.left as u32,
            self.destination.top as u32,
            self.destination.right as u32,
            self.destination.bottom as u32,
            self.source.left as u32,
            self.source.top as u32,
            self.source.right as u32,
            self.source.bottom as u32,
            self.rop.code(),
            format,
            width,
            height,
        ]
    }

    pub(super) fn trailing_len(self) -> Result<usize, Error> {
        self.bitmap.map_or(Ok(0), BlitBitmap::byte_len)
    }

    pub(super) fn write(self, output: &mut [u8]) {
        if let Some(bitmap) = self.bitmap {
            let points = (bitmap.inside.top..bitmap.inside.bottom).flat_map(|y| {
                (bitmap.inside.left..bitmap.inside.right).map(move |x| Point::new(x, y))
            });
            for (word, point) in output.chunks_exact_mut(4).zip(points) {
                word.copy_from_slice(&ColorRef::from_raw(bitmap.pixel(point)).raw().to_le_bytes());
            }
        }
    }

    pub(super) fn decode(payload: &'a [u8]) -> Result<Self, Error> {
        let (prefix, pixels) = payload
            .split_at_checked(PREFIX_WORDS * 4)
            .ok_or(Error::InvalidParameter)?;
        let mut words = [0; PREFIX_WORDS];
        for (word, bytes) in words.iter_mut().zip(prefix.chunks_exact(4)) {
            *word = read_word(bytes)?;
        }
        let [dl, dt, dr, db, sl, st, sr, sb, rop, format, width, height] = words;
        let destination = Rect::new(dl as i32, dt as i32, dr as i32, db as i32);
        let source = Rect::new(sl as i32, st as i32, sr as i32, sb as i32);
        let rop = Rop3::new(rop)?;
        if !rop.uses_source() {
            return Err(Error::InvalidParameter);
        }
        if format == 0 && width == 0 && height == 0 && pixels.is_empty() {
            return Ok(Self::from_destination(destination, source, rop));
        }
        let colors = match format & 0xff {
            1 => RasterColors::Rgb,
            2 => RasterColors::Monochrome,
            3 => RasterColors::Ega,
            _ => return Err(Error::InvalidParameter),
        };
        if width == 0 || height == 0 {
            return Err(Error::InvalidParameter);
        }
        let size = Size {
            width: i32::try_from(width).map_err(|_| Error::InvalidParameter)?,
            height: i32::try_from(height).map_err(|_| Error::InvalidParameter)?,
        };
        let bitmap = BlitBitmap {
            rect: source,
            inside: source.normalized().intersection(size.bounds()),
            colors,
            background: ColorRef::from_raw((format >> 8) ^ ColorRef::WHITE.raw()),
            size,
            pixels: Pixels::Packed(pixels),
        };
        if pixels.is_empty()
            || bitmap.byte_len() != Ok(pixels.len())
            || pixels
                .iter()
                .skip(3)
                .step_by(4)
                .any(|&reserved| reserved != 0)
        {
            return Err(Error::InvalidParameter);
        }
        Ok(Self::from_bitmap(destination, rop, bitmap))
    }

    pub(super) fn play(
        self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        scratch: &mut [u32],
    ) -> Result<(), Error> {
        match self.bitmap {
            Some(bitmap) => gdi.blit_metafile_bitmap(dc, self.destination, bitmap, self.rop),
            None => gdi.stretch_blt(dc, self.destination, dc, self.source, self.rop, scratch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_color_transfer_keeps_the_source_background() {
        let mut source = [0x80, 0, 0x40, 0, 0, 0];
        let mut destination = [0; 2];
        let mut metafile = [0; 128];
        let mut gdi = Gdi::new();
        let src = gdi.create_compatible_dc().unwrap();
        let dst = gdi.create_compatible_dc().unwrap();
        let ega = gdi.create_packed_bitmap(2, 1, 3, 1, &mut source).unwrap();
        let mono = gdi
            .create_packed_bitmap(1, 1, 1, 1, &mut destination)
            .unwrap();
        gdi.select_bitmap(src, ega).unwrap();
        gdi.select_bitmap(dst, mono).unwrap();
        gdi.set_background_color(src, ColorRef::rgb(255, 255, 0))
            .unwrap();
        let recorder = gdi.create_metafile(&mut metafile).unwrap();
        gdi.set_stretch_blt_mode(recorder, crate::StretchBltMode::WhiteOnBlack)
            .unwrap();
        gdi.stretch_blt(
            recorder,
            Rect::new(0, 0, 1, 1),
            src,
            Rect::new(0, 0, 2, 1),
            Rop3::SRCCOPY,
            &mut [],
        )
        .unwrap();
        let sealed = gdi.close_metafile(recorder).unwrap();
        gdi.set_background_color(src, ColorRef::BLACK).unwrap();
        gdi.set_background_color(dst, ColorRef::BLACK).unwrap();
        gdi.play_metafile(dst, sealed).unwrap();
        assert_eq!(gdi.get_pixel(dst, Point::default()), Ok(ColorRef::WHITE));
    }

    #[test]
    fn native_snapshot_keeps_the_ega_reduction_phase_on_an_rgb_destination() {
        let mut source = [0x44, 0, 0x08, 0, 0x02, 0];
        let mut destination = [0; 3];
        let mut metafile = [0; 192];
        let mut gdi = Gdi::new();
        let src = gdi.create_compatible_dc().unwrap();
        let dst = gdi.create_compatible_dc().unwrap();
        let ega = gdi.create_packed_bitmap(7, 1, 3, 1, &mut source).unwrap();
        let rgb = gdi.create_bitmap(3, 1, &mut destination).unwrap();
        gdi.select_bitmap(src, ega).unwrap();
        gdi.select_bitmap(dst, rgb).unwrap();
        let recorder = gdi.create_metafile(&mut metafile).unwrap();
        gdi.set_stretch_blt_mode(recorder, crate::StretchBltMode::ColorOnColor)
            .unwrap();
        gdi.stretch_blt(
            recorder,
            Rect::new(0, 0, 3, 1),
            src,
            Rect::new(0, 0, 7, 1),
            Rop3::SRCCOPY,
            &mut [],
        )
        .unwrap();
        let sealed = gdi.close_metafile(recorder).unwrap();
        gdi.play_metafile(dst, sealed).unwrap();
        assert_eq!(gdi.bitmap_pixels(rgb).unwrap(), [0xff, 0xff00, 0xff0000]);
    }
    use crate::DeviceProfile;

    #[test]
    fn replay_owns_pixels_and_preserves_mirror_phase_clip_and_mono_expansion() {
        let mut recording = [0; 512];
        let mut source_pixels = [0x10, 0x20, 0x30, 0x40];
        let mut mono_pixels = [0, ColorRef::WHITE.raw()];
        let mut output_pixels = [0x99; 18];
        let mut gdi = Gdi::new();
        let source = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(4, 1, &mut source_pixels).unwrap();
        gdi.select_bitmap(source, bitmap).unwrap();
        gdi.intersect_clip_rect(source, Rect::new(0, 0, 1, 1))
            .unwrap();
        let profile = gdi.create_ic(DeviceProfile::Hercules).unwrap();
        let mono = gdi.create_compatible_dc_from(profile).unwrap();
        let mask = gdi
            .create_compatible_bitmap(mono, 2, 1, &mut mono_pixels)
            .unwrap();
        gdi.select_bitmap(mono, mask).unwrap();

        let recorder = gdi.create_metafile(&mut recording).unwrap();
        gdi.set_window_origin(recorder, Point::new(70_000, -80_000))
            .unwrap();
        gdi.bit_blt(
            recorder,
            Rect::new(70_001, -80_000, 70_004, -79_999),
            source,
            Point::new(1, 0),
            Rop3::SRCCOPY,
        )
        .unwrap();
        gdi.stretch_blt(
            recorder,
            Rect::new(70_000, -79_999, 70_006, -79_998),
            source,
            Rect::new(4, 0, -2, 1),
            Rop3::SRCCOPY,
            &mut [],
        )
        .unwrap();
        gdi.set_text_color(recorder, ColorRef::from_raw(0x654321))
            .unwrap();
        gdi.set_background_color(recorder, ColorRef::from_raw(0x123456))
            .unwrap();
        gdi.bit_blt(
            recorder,
            Rect::new(70_001, -79_998, 70_003, -79_997),
            mono,
            Point::default(),
            Rop3::SRCCOPY,
        )
        .unwrap();
        gdi.set_bitmap_pixels(bitmap, &[7; 4]).unwrap();
        gdi.delete_dc(source).unwrap();
        gdi.delete_bitmap(bitmap).unwrap();
        gdi.delete_dc(mono).unwrap();
        gdi.delete_bitmap(mask).unwrap();
        let file = gdi.close_metafile(recorder).unwrap();

        let target = gdi.create_compatible_dc().unwrap();
        let output = gdi.create_bitmap(6, 3, &mut output_pixels).unwrap();
        gdi.select_bitmap(target, output).unwrap();
        gdi.intersect_clip_rect(target, Rect::new(1, 0, 5, 3))
            .unwrap();
        gdi.play_metafile(target, file).unwrap();
        assert_eq!(
            gdi.bitmap_pixels(output).unwrap(),
            &[
                0x99, 0x20, 0x30, 0x40, 0x99, 0x99, 0x99, 0x30, 0x20, 0x10, 0x99, 0x99, 0x99,
                0x654321, 0x123456, 0x99, 0x99, 0x99,
            ]
        );
    }

    #[test]
    fn self_transfers_use_the_playback_surface_and_explicit_overlap_workspace() {
        let mut recording = [0; 128];
        let initial = [1, 2, 3, 4, 5, 6];
        let mut pixels = initial;
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        gdi.bit_blt(
            recorder,
            Rect::new(4, 0, 6, 1),
            recorder,
            Point::default(),
            Rop3::SRCCOPY,
        )
        .unwrap();
        gdi.stretch_blt(
            recorder,
            Rect::new(1, 0, 5, 1),
            recorder,
            Rect::new(0, 0, 2, 1),
            Rop3::SRCCOPY,
            &mut [],
        )
        .unwrap();
        let file = gdi.close_metafile(recorder).unwrap();
        let target = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(6, 1, &mut pixels).unwrap();
        gdi.select_bitmap(target, bitmap).unwrap();
        assert_eq!(gdi.play_metafile(target, file), Err(Error::ScratchTooSmall));
        assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), &[1, 2, 3, 4, 1, 2]);

        gdi.set_bitmap_pixels(bitmap, &initial).unwrap();
        gdi.play_metafile_with_scratch(target, file, &mut [0; 2])
            .unwrap();
        assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), &[1, 1, 1, 2, 2, 2]);
    }

    #[test]
    fn transfer_rejects_truncation_and_leaves_a_full_recording_readable() {
        let mut pixels = [1, 2];
        let mut recording = [0; 80];
        let mut imported = [0; 80];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(2, 1, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        let request = |gdi: &mut Gdi<'_>| {
            gdi.bit_blt(
                recorder,
                Rect::new(0, 0, 2, 1),
                dc,
                Point::default(),
                Rop3::SRCCOPY,
            )
        };
        request(&mut gdi).unwrap();
        assert_eq!(request(&mut gdi), Err(Error::Capacity));
        let file = gdi.close_metafile(recorder).unwrap();
        imported.copy_from_slice(gdi.metafile_bytes(file).unwrap());
        // The source now claims only one valid pixel, but the record still contains two.
        imported[16 + 10 * 4..16 + 11 * 4].copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(
            gdi.get_metafile(&mut imported, 80),
            Err(Error::InvalidParameter)
        );
        assert_eq!(gdi.play_metafile(dc, file), Ok(()));
    }
}
