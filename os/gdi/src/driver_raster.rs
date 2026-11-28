//! Native forms of the OEM GDI raster-driver helpers.

use crate::{
    BackgroundMode, BitmapInfo, ColorRef, DcHandle, Error, FillMode, Gdi, Point, Rect, RegionKind,
    RelAbs, Rop2, StretchBltMode,
};

/// The driver scan flags used by the CompuData monochrome driver.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanStyle {
    RightDifferent = 0,
    RightMatch = 1,
    LeftDifferent = 2,
    LeftMatch = 3,
}

/// Modes set through the OEM WordSet helper. The variant identifies the mode
/// and the value uses that mode's 32-bit native type.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WordSetting {
    Mix(Rop2),
    Background(BackgroundMode),
    Coordinates(RelAbs),
    PolygonFill(FillMode),
    Stretch(StretchBltMode),
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RectStuffOperation {
    IntersectClip,
    ExcludeClip,
    IntersectVisible,
    ExcludeVisible,
}

/// Offsets in the OEM far-pointer dispatch table selected by the Brute helper.
/// These describe the 16-bit driver ABI for inspection of original modules.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BruteEntry {
    BitBlt = 0x00,
    ColorInfo = 0x04,
    EnumObjects = 0x18,
    Output = 0x1c,
    Pixel = 0x20,
    RealizeObject = 0x24,
    StringBlt = 0x28,
    ScanLr = 0x2c,
}

impl BruteEntry {
    /// The count of 16-bit Pascal argument words. The dispatcher's copied
    /// return address and saved registers are excluded.
    pub const fn argument_words(self) -> u32 {
        match self {
            Self::BitBlt => 16,
            Self::ColorInfo => 6,
            Self::EnumObjects | Self::ScanLr => 7,
            Self::Output => 14,
            Self::Pixel => 8,
            Self::RealizeObject => 9,
            Self::StringBlt => 15,
        }
    }
}

impl Gdi<'_> {
    /// Exchange one logical DC mode and return its previous setting.
    pub fn word_set(&mut self, dc: DcHandle, setting: WordSetting) -> Result<WordSetting, Error> {
        match setting {
            WordSetting::Mix(value) => self.set_rop2(dc, value).map(WordSetting::Mix),
            WordSetting::Background(value) => self
                .set_background_mode(dc, value)
                .map(WordSetting::Background),
            WordSetting::Coordinates(value) => {
                self.set_rel_abs(dc, value).map(WordSetting::Coordinates)
            }
            WordSetting::PolygonFill(value) => self
                .set_poly_fill_mode(dc, value)
                .map(WordSetting::PolygonFill),
            WordSetting::Stretch(value) => self
                .set_stretch_blt_mode(dc, value)
                .map(WordSetting::Stretch),
        }
    }

    /// Combine a rectangle with the application clip or the visible region.
    /// Application clip operands use logical coordinates. Visible region
    /// operands use device surface coordinates.
    pub fn rect_stuff(
        &mut self,
        dc: DcHandle,
        operation: RectStuffOperation,
        rect: Rect,
    ) -> Result<RegionKind, Error> {
        match operation {
            RectStuffOperation::IntersectClip => self.intersect_clip_rect(dc, rect),
            RectStuffOperation::ExcludeClip => self.exclude_clip_rect(dc, rect),
            RectStuffOperation::IntersectVisible => self.intersect_vis_rect(dc, rect),
            RectStuffOperation::ExcludeVisible => self.exclude_vis_rect(dc, rect),
        }
    }

    /// Scan a device row beginning at the mapped logical point. Return the
    /// first device X satisfying the style, including the starting pixel if it qualifies.
    /// The scan addresses the underlying surface independently of the DC clip.
    pub fn scan_lr(
        &self,
        dc: DcHandle,
        start: Point,
        color: ColorRef,
        style: ScanStyle,
    ) -> Result<Option<i32>, Error> {
        let start = self.drawing_mapping(dc)?.logical_to_device(start)?;
        let target = self.target(dc)?;
        let size = self.size(target);
        if !size.bounds().contains(start) {
            return Err(Error::InvalidParameter);
        }
        let profile = self.dc_raster_profile(dc)?;
        let physical = profile.nearest_color(color);
        let row = start.y as usize * size.width as usize;
        let pixels = self.pixels(target);
        Ok(scan_row(size.width, start.x, style, |x| {
            profile.nearest_color(ColorRef::from_raw(pixels.read(row + x as usize))) == physical
        }))
    }
}

/// Scan a packed monochrome bitmap using a physical black or white color.
pub fn dm_scan_lr(
    info: BitmapInfo,
    bitmap: &[u8],
    start: Point,
    physical_color: ColorRef,
    style: ScanStyle,
) -> Result<Option<i32>, Error> {
    info.validate()?;
    let width = i32::try_from(info.width).map_err(|_| Error::InvalidParameter)?;
    if info.bits_per_pixel != 1
        || info.planes != 1
        || !matches!(physical_color, ColorRef::BLACK | ColorRef::WHITE)
        || start.x < 0
        || start.x >= width
        || start.y < 0
        || start.y as u32 >= info.height
    {
        return Err(Error::InvalidParameter);
    }
    bitmap
        .get(..info.packed_len()?)
        .ok_or(Error::InvalidParameter)?;
    let white = physical_color == ColorRef::WHITE;
    let row = start.y as usize * info.width_bytes as usize;
    Ok(scan_row(width, start.x, style, |x| {
        let x = x as usize;
        let is_white = bitmap[row + x / 8] & (0x80 >> (x % 8)) != 0;
        is_white == white
    }))
}

fn scan_row(
    width: i32,
    x: i32,
    style: ScanStyle,
    mut matches: impl FnMut(i32) -> bool,
) -> Option<i32> {
    let want_match = style as u32 & 1 != 0;
    let predicate = |&candidate: &i32| matches(candidate) == want_match;
    if style as u32 & 2 == 0 {
        (x..width).find(predicate)
    } else {
        (0..=x).rev().find(predicate)
    }
}

/// Transpose eight packed scanlines into vertical bytes, one per source column.
/// Each source row is MSB first. A negative stride reverses the input row order.
/// Both slices need `abs(width_bytes) * 8` bytes. Extra bytes remain untouched.
pub fn dm_transpose(source: &[u8], destination: &mut [u8], width_bytes: i32) -> Result<(), Error> {
    let stride = usize::try_from(width_bytes.unsigned_abs()).map_err(|_| Error::Overflow)?;
    let count = stride.checked_mul(8).ok_or(Error::Overflow)?;
    let source = source.get(..count).ok_or(Error::InvalidParameter)?;
    let destination = destination.get_mut(..count).ok_or(Error::ScratchTooSmall)?;
    for (column, vertical_byte) in destination.iter_mut().enumerate() {
        let mask = 0x80 >> (column % 8);
        let mut value = 0;
        for row in 0..8 {
            let source_row = if width_bytes < 0 { 7 - row } else { row };
            let pixel = source[source_row * stride + column / 8] & mask != 0;
            value = (value << 1) | u8::from(pixel);
        }
        *vertical_byte = value;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_scan_flags_and_inclusive_start_match_oem() {
        let info = BitmapInfo::new(8, 2, 1).unwrap();
        let bitmap = [0x38, 0xff, 0x01, 0xff];
        let scan =
            |x, y, style| dm_scan_lr(info, &bitmap, Point::new(x, y), ColorRef::WHITE, style);
        assert_eq!(scan(1, 0, ScanStyle::RightMatch), Ok(Some(2)));
        assert_eq!(scan(2, 0, ScanStyle::RightDifferent), Ok(Some(5)));
        assert_eq!(scan(6, 0, ScanStyle::LeftMatch), Ok(Some(4)));
        assert_eq!(scan(4, 0, ScanStyle::LeftDifferent), Ok(Some(1)));
        assert_eq!(scan(2, 0, ScanStyle::RightMatch), Ok(Some(2)));
        assert_eq!(scan(4, 0, ScanStyle::LeftMatch), Ok(Some(4)));
        assert_eq!(scan(6, 0, ScanStyle::RightMatch), Ok(None));
        assert_eq!(scan(0, 1, ScanStyle::RightMatch), Ok(Some(7)));
        assert_eq!(
            scan(8, 1, ScanStyle::RightMatch),
            Err(Error::InvalidParameter)
        );
    }

    #[test]
    fn dc_scan_applies_mapping_and_surface_origin_without_application_clip() {
        let red = ColorRef::rgb(180, 0, 0);
        let green = ColorRef::rgb(0, 180, 0);
        let mut data = [0, red.raw(), red.raw(), green.raw(), 0, green.raw()];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(6, 1, &mut data).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_viewport_origin(dc, Point::new(1, 0)).unwrap();
        gdi.set_dc_origin(dc, Point::new(2, 0)).unwrap();
        gdi.intersect_clip_rect(dc, Rect::new(0, 0, 1, 1)).unwrap();
        assert_eq!(
            gdi.scan_lr(dc, Point::new(0, 0), red, ScanStyle::LeftMatch),
            Ok(Some(2))
        );
        assert_eq!(
            gdi.scan_lr(dc, Point::new(0, 0), green, ScanStyle::RightMatch),
            Ok(Some(3))
        );
        assert_eq!(
            gdi.scan_lr(dc, Point::new(0, 0), green, ScanStyle::RightDifferent),
            Ok(Some(4))
        );
        assert_eq!(
            gdi.scan_lr(dc, Point::new(4, 0), red, ScanStyle::RightMatch),
            Err(Error::InvalidParameter)
        );
    }

    #[test]
    fn dc_scan_compares_physical_colors_on_monochrome_targets() {
        let dim = ColorRef::rgb(0, 255, 0);
        let bright = ColorRef::rgb(140, 140, 140);
        let mut data = [dim.raw(), bright.raw()];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi
            .create_bitmap_indirect(BitmapInfo::new(2, 1, 1).unwrap(), None, &mut data)
            .unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        assert_eq!(
            gdi.scan_lr(dc, Point::new(0, 0), ColorRef::WHITE, ScanStyle::RightMatch),
            Ok(Some(1))
        );
        assert_eq!(
            gdi.scan_lr(dc, Point::new(0, 0), dim, ScanStyle::RightDifferent),
            Ok(Some(1))
        );
    }

    #[test]
    fn transpose_lane_order_and_negative_stride_match_oem() {
        let source = [
            0x80, 0x00, 0x00, 0x08, 0x20, 0, 0, 0x08, 0x80, 0, 0, 0, 0x01, 0, 0, 0x01,
        ];
        let mut forward = [0xfe; 18];
        let mut reverse = [0xfe; 16];
        dm_transpose(&source, &mut forward, 2).unwrap();
        assert_eq!(
            forward,
            [0x88, 0, 0x20, 0, 0, 0, 0, 0x02, 0, 0, 0, 0, 0x50, 0, 0, 0x01, 0xfe, 0xfe]
        );
        dm_transpose(&source, &mut reverse, -2).unwrap();
        assert_eq!(
            reverse,
            [0x11, 0, 4, 0, 0, 0, 0, 0x40, 0, 0, 0, 0, 0x0a, 0, 0, 0x80]
        );
        assert_eq!(
            dm_transpose(&source, &mut reverse, 3),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            dm_transpose(&source, &mut reverse[..12], 2),
            Err(Error::ScratchTooSmall)
        );
        assert_eq!(reverse[15], 0x80);
    }

    #[test]
    fn word_and_rect_helpers_route_their_respective_context_attributes() {
        let mut data = [0; 20];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(5, 4, &mut data).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let saved = gdi.save_dc(dc).unwrap();
        assert_eq!(
            gdi.word_set(dc, WordSetting::Mix(Rop2::XOR_PEN)),
            Ok(WordSetting::Mix(Rop2::COPY_PEN))
        );
        assert_eq!(
            gdi.word_set(dc, WordSetting::Background(BackgroundMode::Transparent)),
            Ok(WordSetting::Background(BackgroundMode::Opaque))
        );
        assert_eq!(
            gdi.word_set(dc, WordSetting::Coordinates(RelAbs::Relative)),
            Ok(WordSetting::Coordinates(RelAbs::Absolute))
        );
        assert_eq!(
            gdi.word_set(dc, WordSetting::PolygonFill(FillMode::Winding)),
            Ok(WordSetting::PolygonFill(FillMode::Alternate))
        );
        assert_eq!(
            gdi.word_set(dc, WordSetting::Stretch(StretchBltMode::WhiteOnBlack)),
            Ok(WordSetting::Stretch(StretchBltMode::BlackOnWhite))
        );
        gdi.restore_dc(dc, saved).unwrap();
        assert_eq!(gdi.rop2(dc), Ok(Rop2::COPY_PEN));
        assert_eq!(gdi.background_mode(dc), Ok(BackgroundMode::Opaque));
        assert_eq!(gdi.rel_abs(dc), Ok(RelAbs::Absolute));
        assert_eq!(gdi.poly_fill_mode(dc), Ok(FillMode::Alternate));
        assert_eq!(gdi.stretch_blt_mode(dc), Ok(StretchBltMode::BlackOnWhite));

        gdi.set_viewport_origin(dc, Point::new(1, 0)).unwrap();
        gdi.rect_stuff(dc, RectStuffOperation::IntersectClip, Rect::new(0, 0, 3, 4))
            .unwrap();
        gdi.rect_stuff(
            dc,
            RectStuffOperation::IntersectVisible,
            Rect::new(2, 0, 5, 4),
        )
        .unwrap();
        gdi.rect_stuff(
            dc,
            RectStuffOperation::ExcludeVisible,
            Rect::new(4, 0, 5, 4),
        )
        .unwrap();
        gdi.rect_stuff(dc, RectStuffOperation::ExcludeClip, Rect::new(1, 0, 2, 4))
            .unwrap();
        assert_eq!(
            gdi.rgn_box(gdi.inquire_vis_rgn(dc).unwrap()).unwrap().1,
            Rect::new(2, 0, 4, 4)
        );
        assert_eq!(
            gdi.clip_box(dc),
            Ok((RegionKind::Simple, Rect::new(2, 0, 3, 4)))
        );
    }
}
