use crate::context::{BitmapStorage, Brush};
use crate::font::LogFont;
use crate::surface::RasterColors;
use crate::{
    BitmapHandle, BrushHandle, ColorRef, DcHandle, Error, Gdi, Hatch, Object, PenHandle, Point,
};

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PenStyle {
    Solid = 0,
    Dash = 1,
    Dot = 2,
    DashDot = 3,
    DashDotDot = 4,
    Null = 5,
}

impl PenStyle {
    pub(crate) const fn from_code(code: u32) -> Result<Self, Error> {
        Ok(match code {
            0 => Self::Solid,
            1 => Self::Dash,
            2 => Self::Dot,
            3 => Self::DashDot,
            4 => Self::DashDotDot,
            5 => Self::Null,
            _ => return Err(Error::InvalidParameter),
        })
    }

    /// CDMAGDA.DRV segment 1 has these MSB-first masks at 0x136e.
    pub(crate) const fn raster_mask(self) -> u8 {
        match self {
            Self::Solid => 0xff,
            Self::Dash => 0xe7,
            Self::Dot => 0xaa,
            Self::DashDot => 0xe4,
            Self::DashDotDot => 0xea,
            Self::Null => 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogPen {
    pub style: PenStyle,
    pub width: Point,
    pub color: ColorRef,
}

impl LogPen {
    pub const fn solid(color: ColorRef) -> Self {
        Self {
            style: PenStyle::Solid,
            width: Point::new(0, 0),
            color,
        }
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrushStyle {
    Solid = 0,
    Hollow = 1,
    Hatched = 2,
    Pattern = 3,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LogBrush {
    pub style: BrushStyle,
    pub color: ColorRef,
    /// A hatch style number or a bitmap handle, according to `style`.
    pub hatch: u32,
}

impl LogBrush {
    pub const fn solid(color: ColorRef) -> Self {
        Self {
            style: BrushStyle::Solid,
            color,
            hatch: 0,
        }
    }

    pub const fn hatched(hatch: Hatch, color: ColorRef) -> Self {
        Self {
            style: BrushStyle::Hatched,
            color,
            hatch: hatch as u32,
        }
    }

    pub const fn pattern(bitmap: BitmapHandle) -> Self {
        Self {
            style: BrushStyle::Pattern,
            color: ColorRef::BLACK,
            hatch: bitmap.raw(),
        }
    }
}

/// Logical bitmap metadata. Packed data is passed in a separate byte slice.
/// `width_bytes` is the word-aligned scanline stride for one plane. For
/// COLORREF-backed surfaces, monochrome pixels are MSB first and color bytes
/// follow little-endian COLORREF order, with a zero high byte at 32 bpp.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BitmapInfo {
    pub bitmap_type: u32,
    pub width: u32,
    pub height: u32,
    pub width_bytes: u32,
    pub planes: u32,
    pub bits_per_pixel: u32,
}

impl BitmapInfo {
    pub(crate) const STOCK_MONOCHROME: Self = Self {
        bitmap_type: 0,
        width: 1,
        height: 1,
        width_bytes: 2,
        planes: 1,
        bits_per_pixel: 1,
    };

    pub fn new(width: u32, height: u32, bits_per_pixel: u32) -> Result<Self, Error> {
        let info = Self::with_format(width, height, 1, bits_per_pixel)?;
        info.validate()?;
        Ok(info)
    }

    /// Compute the minimum word-aligned stride of a device-dependent format.
    pub fn with_format(
        width: u32,
        height: u32,
        planes: u32,
        bits_per_pixel: u32,
    ) -> Result<Self, Error> {
        let width_bytes =
            u32::try_from((u64::from(width) * u64::from(bits_per_pixel)).div_ceil(16) * 2)
                .map_err(|_| Error::Overflow)?;
        let info = Self {
            bitmap_type: 0,
            width,
            height,
            width_bytes,
            planes,
            bits_per_pixel,
        };
        info.validate_packed()?;
        Ok(info)
    }

    pub fn packed_len(self) -> Result<usize, Error> {
        let bytes = (u64::from(self.width_bytes) * u64::from(self.height))
            .checked_mul(u64::from(self.planes))
            .ok_or(Error::Overflow)?;
        let count = u32::try_from(bytes).map_err(|_| Error::Overflow)?;
        usize::try_from(count).map_err(|_| Error::Overflow)
    }

    pub(crate) fn validate(self) -> Result<(), Error> {
        if !matches!(
            (self.planes, self.bits_per_pixel),
            (1, 1 | 24 | 32) | (3, 1)
        ) {
            return Err(Error::InvalidParameter);
        }
        self.validate_packed()
    }

    pub(crate) fn raster_colors(self) -> RasterColors {
        RasterColors::for_format(self.planes, self.bits_per_pixel)
    }

    pub(crate) fn validate_packed(self) -> Result<(), Error> {
        let meaningful_bits = u64::from(self.width) * u64::from(self.bits_per_pixel);
        if self.bitmap_type != 0
            || self.width == 0
            || self.height == 0
            || self.planes == 0
            || self.bits_per_pixel == 0
            || self.width_bytes & 1 != 0
            || u64::from(self.width_bytes) * 8 < meaningful_bits
        {
            return Err(Error::InvalidParameter);
        }
        self.packed_len()?;
        Ok(())
    }
}

/// The two directions of the OEM BitmapBits transfer.
pub enum BitmapBits<'a> {
    Read(&'a mut [u8]),
    Write(&'a [u8]),
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnumObjectKind {
    Pen = 1,
    Brush = 2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObjectInfo {
    Pen(LogPen),
    Brush(LogBrush),
    Bitmap(BitmapInfo),
    Font(LogFont),
}

impl<'a> Gdi<'a> {
    /// Create a logical pen. Its physical width is resolved against the output DC.
    pub fn create_pen_indirect(&mut self, pen: LogPen) -> Result<PenHandle, Error> {
        self.add_pen(pen)
    }

    pub fn create_brush_indirect(&mut self, brush: LogBrush) -> Result<BrushHandle, Error> {
        let paint = match brush.style {
            BrushStyle::Solid => Brush::Solid(brush.color),
            BrushStyle::Hollow => Brush::Null,
            BrushStyle::Hatched => {
                let hatch = HATCHES
                    .get(brush.hatch as usize)
                    .ok_or(Error::InvalidParameter)?;
                Brush::Hatched {
                    hatch: *hatch,
                    color: brush.color,
                    alignment: Brush::UNREALIZED,
                }
            }
            BrushStyle::Pattern => {
                self.realize_pattern(BitmapHandle::from_raw(brush.hatch))?
            }
        };
        let logical = if brush.style == BrushStyle::Pattern {
            LogBrush {
                color: ColorRef::BLACK,
                ..brush
            }
        } else {
            brush
        };
        self.add_brush(logical, paint)
    }

    /// Copy packed initial pixels into a caller-owned COLORREF surface.
    pub fn create_bitmap_indirect(
        &mut self,
        info: BitmapInfo,
        initial: Option<&[u8]>,
        storage: &'a mut [u32],
    ) -> Result<BitmapHandle, Error> {
        info.validate()?;
        let length = info.packed_len()?;
        let initial = initial
            .map(|bytes| bytes.get(..length).ok_or(Error::InvalidParameter))
            .transpose()?;
        let bitmap = self.add_bitmap(info, storage)?;
        if let Some(initial) = initial {
            self.set_bitmap_bits(bitmap, initial)?;
        }
        Ok(bitmap)
    }

    /// Create a device-dependent bitmap, copying the optional initial bytes
    /// into the supplied backing storage. Zero dimensions select the stock bitmap.
    pub fn create_device_bitmap(
        &mut self,
        width: u32,
        height: u32,
        planes: u32,
        bits_per_pixel: u32,
        initial: Option<&[u8]>,
        storage: &'a mut [u8],
    ) -> Result<BitmapHandle, Error> {
        if width == 0 || height == 0 {
            return Ok(BitmapHandle::STOCK_MONOCHROME);
        }
        self.create_device_bitmap_indirect(
            BitmapInfo::with_format(width, height, planes, bits_per_pixel)?,
            initial,
            storage,
        )
    }

    /// Create a device-dependent bitmap with the specified word-aligned stride.
    /// Without initial bytes, the caller's storage supplies the uninitialized contents.
    pub fn create_device_bitmap_indirect(
        &mut self,
        info: BitmapInfo,
        initial: Option<&[u8]>,
        storage: &'a mut [u8],
    ) -> Result<BitmapHandle, Error> {
        if info.width == 0 || info.height == 0 {
            return Ok(BitmapHandle::STOCK_MONOCHROME);
        }
        let length = info.packed_len()?;
        let initial = initial
            .map(|bytes| bytes.get(..length).ok_or(Error::InvalidParameter))
            .transpose()?;
        let bitmap = self.create_packed_bitmap_indirect(info, storage)?;
        if let Some(initial) = initial {
            self.set_bitmap_bits(bitmap, initial)?;
        }
        Ok(bitmap)
    }

    /// Register the caller's existing device-format bytes with the default stride.
    pub fn create_packed_bitmap(
        &mut self,
        width: u32,
        height: u32,
        planes: u32,
        bits_per_pixel: u32,
        storage: &'a mut [u8],
    ) -> Result<BitmapHandle, Error> {
        self.create_packed_bitmap_indirect(
            BitmapInfo::with_format(width, height, planes, bits_per_pixel)?,
            storage,
        )
    }

    /// Register device-format bytes with an explicit stride. Bit transfer is
    /// byte-for-byte, including row padding. One- and three-plane bitmaps
    /// with one bit per plane can also be selected for drawing.
    pub fn create_packed_bitmap_indirect(
        &mut self,
        info: BitmapInfo,
        storage: &'a mut [u8],
    ) -> Result<BitmapHandle, Error> {
        info.validate_packed()?;
        self.insert_bitmap(info, BitmapStorage::Packed(storage), false)
    }

    /// Transfer up to one packed byte per byte of the caller's slice.
    /// COLORREF-backed surfaces canonicalize padding and reserved bits to zero.
    pub fn bitmap_bits(
        &mut self,
        bitmap: BitmapHandle,
        transfer: BitmapBits<'_>,
    ) -> Result<u32, Error> {
        match transfer {
            BitmapBits::Read(bytes) => self.get_bitmap_bits(bitmap, bytes),
            BitmapBits::Write(bytes) => self.set_bitmap_bits(bitmap, bytes),
        }
    }

    pub fn get_bitmap_bits(
        &self,
        bitmap: BitmapHandle,
        bytes: &mut [u8],
    ) -> Result<u32, Error> {
        let info = self.bitmap_info(bitmap)?;
        let count = transfer_count(info, bytes.len())?;
        if bitmap == BitmapHandle::STOCK_MONOCHROME {
            bytes[..count as usize].copy_from_slice(&self.stock_bitmap_bits[..count as usize]);
            return Ok(count);
        }
        if let BitmapStorage::Packed(storage) = self.bitmap_storage(bitmap)? {
            bytes[..count as usize].copy_from_slice(&storage[..count as usize]);
            return Ok(count);
        }
        let layout = PackedLayout::new(info);
        let pixels = self.bitmap_pixels(bitmap)?;
        for (index, byte) in bytes[..count as usize].iter_mut().enumerate() {
            *byte = layout.read(pixels, index);
        }
        Ok(count)
    }

    pub fn set_bitmap_bits(
        &mut self,
        bitmap: BitmapHandle,
        bytes: &[u8],
    ) -> Result<u32, Error> {
        let info = self.bitmap_info(bitmap)?;
        let count = transfer_count(info, bytes.len())?;
        if bitmap == BitmapHandle::STOCK_MONOCHROME {
            self.stock_bitmap_bits[..count as usize].copy_from_slice(&bytes[..count as usize]);
            return Ok(count);
        }
        if let BitmapStorage::Packed(storage) = self.bitmap_storage_mut(bitmap)? {
            storage[..count as usize].copy_from_slice(&bytes[..count as usize]);
            return Ok(count);
        }
        let layout = PackedLayout::new(info);
        let pixels = self.bitmap_pixels_mut(bitmap)?;
        for (index, &byte) in bytes[..count as usize].iter().enumerate() {
            layout.write(pixels, index, byte);
        }
        Ok(count)
    }

    /// Retrieve the logical attributes of a pen, brush, bitmap or font.
    pub fn get_object(&self, object: Object) -> Result<ObjectInfo, Error> {
        Ok(match object {
            Object::Pen(handle) => ObjectInfo::Pen(self.log_pen(handle)?),
            Object::Brush(handle) => ObjectInfo::Brush(self.log_brush(handle)?),
            Object::Bitmap(handle) => ObjectInfo::Bitmap(self.bitmap_info(handle)?),
            Object::Font(handle) => ObjectInfo::Font(self.log_font(handle)?),
            Object::Region(_) => return Err(Error::InvalidParameter),
        })
    }

    /// Copy the requested prefix of the native logical descriptor in little-endian
    /// order. A bitmap descriptor's tail is zero-filled, matching OEM GetObject.
    pub fn get_object_bytes(&self, object: Object, bytes: &mut [u8]) -> Result<u32, Error> {
        let written = match self.get_object(object)? {
            ObjectInfo::Pen(pen) => copy_words(
                bytes,
                &[
                    pen.style as u32,
                    pen.width.x as u32,
                    pen.width.y as u32,
                    pen.color.raw(),
                ],
            ),
            ObjectInfo::Brush(brush) => {
                copy_words(bytes, &[brush.style as u32, brush.color.raw(), brush.hatch])
            }
            ObjectInfo::Bitmap(info) => {
                let count = u32::try_from(bytes.len()).map_err(|_| Error::Overflow)?;
                let written = copy_words(
                    bytes,
                    &[
                        info.bitmap_type,
                        info.width,
                        info.height,
                        info.width_bytes,
                        info.planes,
                        info.bits_per_pixel,
                    ],
                );
                bytes[written..].fill(0);
                return Ok(count);
            }
            ObjectInfo::Font(font) => {
                let mut written = copy_words(bytes, &font.fields());
                let name_len = font.face.len().min(bytes.len() - written);
                bytes[written..written + name_len].copy_from_slice(&font.face[..name_len]);
                written += name_len;
                written
            }
        };
        Ok(written as u32)
    }

    /// Enumerate logical pens and brushes using the DC raster's OEM palette order.
    /// A native RGB raster exposes the default stock enumeration.
    pub fn enum_objects(
        &self,
        dc: DcHandle,
        kind: EnumObjectKind,
        mut callback: impl FnMut(ObjectInfo) -> i32,
    ) -> Result<i32, Error> {
        let ega = self.dc_raster_profile(dc)? == RasterColors::Ega;
        let colors: &[ColorRef] = if ega {
            &EGA_ENUM_COLORS
        } else {
            &[ColorRef::BLACK, ColorRef::WHITE]
        };
        let mut result = 0;
        let mut emit = |info| {
            result = callback(info);
            result != 0
        };
        match kind {
            EnumObjectKind::Pen => {
                for style in [
                    PenStyle::Solid,
                    PenStyle::Dash,
                    PenStyle::Dot,
                    PenStyle::DashDot,
                    PenStyle::DashDotDot,
                ] {
                    for &color in colors {
                        if !emit(ObjectInfo::Pen(LogPen {
                            style,
                            ..LogPen::solid(color)
                        })) {
                            return Ok(0);
                        }
                    }
                }
            }
            EnumObjectKind::Brush => {
                let shades = [255, 192, 128, 64, 0];
                if ega {
                    for red in shades {
                        for green in shades {
                            for blue in shades {
                                if !emit(ObjectInfo::Brush(LogBrush::solid(ColorRef::rgb(
                                    red, green, blue,
                                )))) {
                                    return Ok(0);
                                }
                            }
                        }
                    }
                } else {
                    for shade in shades {
                        if !emit(ObjectInfo::Brush(LogBrush::solid(ColorRef::rgb(
                            shade, shade, shade,
                        )))) {
                            return Ok(0);
                        }
                    }
                }
                for hatch in HATCHES.into_iter().rev() {
                    for &color in colors {
                        if !emit(ObjectInfo::Brush(LogBrush::hatched(hatch, color))) {
                            return Ok(0);
                        }
                    }
                }
            }
        }
        Ok(result)
    }
}

// EGAHIRES.DRV and EGALORES.DRV, segment 1, table at 0167 read backwards.
const EGA_ENUM_COLORS: [ColorRef; 8] = [
    ColorRef::WHITE,
    ColorRef::rgb(0, 255, 255),
    ColorRef::rgb(255, 0, 255),
    ColorRef::rgb(0, 0, 255),
    ColorRef::rgb(255, 255, 0),
    ColorRef::rgb(0, 255, 0),
    ColorRef::rgb(255, 0, 0),
    ColorRef::BLACK,
];

const HATCHES: [Hatch; 6] = [
    Hatch::Horizontal,
    Hatch::Vertical,
    Hatch::ForwardDiagonal,
    Hatch::BackwardDiagonal,
    Hatch::Cross,
    Hatch::DiagonalCross,
];

fn copy_words(out: &mut [u8], words: &[u32]) -> usize {
    let count = out.len().min(words.len() * 4);
    for (destination, value) in out
        .iter_mut()
        .zip(words.iter().flat_map(|word| word.to_le_bytes()))
    {
        *destination = value;
    }
    count
}

fn transfer_count(info: BitmapInfo, buffer_len: usize) -> Result<u32, Error> {
    u32::try_from(buffer_len.min(info.packed_len()?)).map_err(|_| Error::Overflow)
}

pub(crate) fn monochrome_pixel(color: u32) -> bool {
    crate::DeviceProfile::Hercules.nearest_color(ColorRef::from_raw(color)) == ColorRef::WHITE
}

struct PackedLayout {
    stride: usize,
    width: usize,
    plane_len: usize,
    rgb_planes: bool,
    color_bytes: usize,
}

impl PackedLayout {
    fn new(info: BitmapInfo) -> Self {
        Self {
            stride: info.width_bytes as usize,
            width: info.width as usize,
            plane_len: info.width_bytes as usize * info.height as usize,
            rgb_planes: info.planes == 3,
            color_bytes: (info.bits_per_pixel / 8) as usize,
        }
    }

    fn offset(&self, index: usize) -> (usize, usize) {
        (
            (index % self.plane_len) / self.stride * self.width,
            index % self.stride,
        )
    }

    fn read(&self, pixels: &[u32], index: usize) -> u8 {
        let (row, column) = self.offset(index);
        if self.color_bytes == 0 {
            if column >= self.width.div_ceil(8) {
                return 0;
            }
            // A scanline stores its leftmost pixel in bit 7 of the first byte.
            let start = column * 8;
            let mut byte = 0;
            for bit in 0..8.min(self.width - start) {
                let pixel = pixels[row + start + bit];
                let set = if self.rgb_planes {
                    pixel & (0x80 << (8 * (index / self.plane_len))) != 0
                } else {
                    monochrome_pixel(pixel)
                };
                byte |= u8::from(set) << (7 - bit);
            }
            byte
        } else {
            let pixel = column / self.color_bytes;
            let channel = column % self.color_bytes;
            if pixel < self.width && channel < 3 {
                pixels[row + pixel].to_le_bytes()[channel]
            } else {
                0
            }
        }
    }

    fn write(&self, pixels: &mut [u32], index: usize, byte: u8) {
        let (row, column) = self.offset(index);
        if self.color_bytes == 0 {
            if column >= self.width.div_ceil(8) {
                return;
            }
            let start = column * 8;
            for bit in 0..8.min(self.width - start) {
                let set = byte & (0x80 >> bit) != 0;
                let pixel = &mut pixels[row + start + bit];
                if self.rgb_planes {
                    let channel = 0xff << (8 * (index / self.plane_len));
                    *pixel = (*pixel & !channel) | if set { channel } else { 0 };
                } else {
                    *pixel = if set { ColorRef::WHITE.raw() } else { 0 };
                }
            }
        } else {
            let pixel = column / self.color_bytes;
            let channel = column % self.color_bytes;
            if pixel < self.width && channel < 3 {
                let cell = &mut pixels[row + pixel];
                let mut color = cell.to_le_bytes();
                color[channel] = byte;
                *cell = ColorRef::from_raw(u32::from_le_bytes(color)).raw();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PenHandle, Rect, Rop3};

    #[test]
    fn oem_bitmap_creation_copies_source_or_returns_the_stock_handle() {
        let mut storage = [0x7e; 18];
        let mut empty = [0x13; 8];
        let mut small = [0x20; 7];
        let mut invalid = [0x6d; 8];
        let mut initial = [0xa5, 0x5b, 0xc8, 0xf1, 0x37, 0xd9, 0x8d, 0x72];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let stock = gdi.create_device_bitmap(0, 2, 1, 1, None, &mut []).unwrap();
        let info = BitmapInfo::with_format(5, 2, 1, 1).unwrap();
        assert_eq!(
            gdi.create_device_bitmap_indirect(BitmapInfo { height: 0, ..info }, None, &mut []),
            Ok(stock)
        );
        assert_eq!(gdi.bitmap_dimensions(stock), Ok((1, 1)));
        assert_eq!(gdi.bitmap_info(stock), BitmapInfo::with_format(1, 1, 1, 1));
        let mut bits = [0x6d; 10];
        assert_eq!(gdi.get_bitmap_bits(stock, &mut bits), Ok(2));
        assert_eq!(&bits[..3], [0, 0, 0x6d]);
        assert_eq!(gdi.set_bitmap_bits(stock, &initial), Ok(2));
        gdi.delete_object(Object::Bitmap(stock)).unwrap();
        assert_eq!(gdi.get_bitmap_bits(stock, &mut bits), Ok(2));
        assert_eq!(&bits[..3], [0xa5, 0x5b, 0x6d]);
        bits.fill(0x6d);
        let info = BitmapInfo {
            width_bytes: 4,
            ..info
        };
        assert_eq!(
            gdi.create_device_bitmap_indirect(
                BitmapInfo {
                    width_bytes: 3,
                    ..info
                },
                Some(&initial),
                &mut invalid,
            ),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            gdi.create_device_bitmap_indirect(info, Some(&initial), &mut small),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            gdi.create_device_bitmap_indirect(info, Some(&initial[..7]), &mut storage),
            Err(Error::InvalidParameter)
        );
        let bitmap = gdi
            .create_device_bitmap_indirect(info, Some(&initial), &mut empty)
            .unwrap();
        initial.fill(0x91);
        assert_eq!(gdi.get_bitmap_bits(bitmap, &mut bits), Ok(8));
        assert_eq!(
            bits,
            [0xa5, 0x5b, 0xc8, 0xf1, 0x37, 0xd9, 0x8d, 0x72, 0x6d, 0x6d]
        );
        assert_eq!(
            gdi.select_object(dc, Object::Bitmap(bitmap)),
            Ok(Some(Object::Bitmap(stock)))
        );
        assert_eq!(
            gdi.select_object(dc, Object::Bitmap(stock)),
            Ok(Some(Object::Bitmap(bitmap)))
        );
        let backing = gdi.delete_packed_bitmap(bitmap).unwrap();
        let uninitialized = gdi
            .create_device_bitmap_indirect(info, None, backing)
            .unwrap();
        assert_eq!(gdi.get_bitmap_bits(uninitialized, &mut bits), Ok(8));
        assert_eq!(
            bits,
            [0xa5, 0x5b, 0xc8, 0xf1, 0x37, 0xd9, 0x8d, 0x72, 0x6d, 0x6d]
        );
    }

    #[test]
    fn packed_ddb_transfers_keep_plane_bytes_and_padding_exactly() {
        // The OEM GetBitmapBits probe returned these lengths for width 5 and
        // height 2, and copied every byte, including the nonzero padding.
        let initial = [
            0xa5, 0x5b, 0xc8, 0xf1, 0x37, 0xd9, 0x8d, 0x72, 0x15, 0x53, 0xb2, 0x8b, 0xef,
            0xcc, 0x76, 0x65,
        ];
        let mut buffers = [[0; 16]; 5];
        let mut oversized = [0x80; 24];
        let mut short = [0x12; 7];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        for ((planes, depth, length), raw) in
            [(1, 1, 4), (2, 1, 8), (4, 1, 16), (1, 4, 8), (1, 8, 12)]
                .into_iter()
                .zip(&mut buffers)
        {
            let bitmap = gdi
                .create_device_bitmap(5, 2, planes, depth, Some(&initial), raw)
                .unwrap();
            let info = BitmapInfo::with_format(5, 2, planes, depth).unwrap();
            assert_eq!(
                gdi.get_object(Object::Bitmap(bitmap)),
                Ok(ObjectInfo::Bitmap(info))
            );
            assert_eq!(info.packed_len(), Ok(length));
            if (planes, depth) == (1, 1) {
                assert_eq!(gdi.select_bitmap(dc, bitmap), Ok(None));
                assert_eq!(gdi.select_default_bitmap(dc), Ok(Some(bitmap)));
            } else {
                assert_eq!(gdi.select_bitmap(dc, bitmap), Err(Error::InvalidParameter));
            }
            assert_eq!(gdi.delete_bitmap(bitmap), Err(Error::InvalidParameter));

            let mut output = [0xa2; 19];
            assert_eq!(
                gdi.bitmap_bits(bitmap, BitmapBits::Read(&mut output)),
                Ok(length as u32)
            );
            assert_eq!(&output[..length], &initial[..length]);
            assert_eq!(output[length..], [0xa2; 19][length..]);
            assert_eq!(gdi.set_bitmap_bits(bitmap, &[0xcc, 0x4e, 0x23]), Ok(3));
            let saved = gdi.delete_packed_bitmap(bitmap).unwrap();
            assert_eq!(&saved[..3], &[0xcc, 0x4e, 0x23]);
            assert_eq!(&saved[3..length], &initial[3..length]);
            assert_eq!(saved[length..], [0; 16][length..]);
            assert_eq!(
                gdi.get_bitmap_bits(bitmap, &mut output),
                Err(Error::InvalidHandle)
            );
        }

        let info = BitmapInfo {
            width_bytes: 6,
            ..BitmapInfo::with_format(4, 2, 2, 1).unwrap()
        };
        assert_eq!(
            gdi.create_packed_bitmap_indirect(info, &mut short),
            Err(Error::InvalidParameter)
        );
        let bitmap = gdi
            .create_packed_bitmap_indirect(info, &mut oversized)
            .unwrap();
        assert_eq!(gdi.set_bitmap_bits(bitmap, &[0xff; 28]), Ok(24));
        gdi.delete_object(Object::Bitmap(bitmap)).unwrap();
        assert_eq!(gdi.bitmap_dimensions(bitmap), Err(Error::InvalidHandle));
        assert_eq!(
            BitmapInfo::with_format(70_000, 2, 3, 1)
                .unwrap()
                .packed_len(),
            Ok(52_500)
        );
        assert_eq!(
            BitmapInfo::with_format(u32::MAX, u32::MAX, u32::MAX, 1),
            Err(Error::Overflow)
        );
    }

    #[test]
    fn planar_memory_dc_rasterizes_in_place_and_captures_color_pixels() {
        use crate::{DeviceCap, DeviceProfile, Rop2};

        let mut planes: [u8; 24] = core::array::from_fn(|i| [0x00, 0x7f, 0x5a, 0xa5][i % 4]);
        let mut backing = [0; 9 * 2];
        let mut compatible = [0; 9 * 2];
        let mut recording = [0; 160];
        let mut gdi = Gdi::new();
        let source = gdi.create_compatible_dc().unwrap();
        let info = BitmapInfo::with_format(9, 2, 3, 1).unwrap();
        let bitmap = gdi
            .create_packed_bitmap_indirect(
                BitmapInfo {
                    width_bytes: 4,
                    ..info
                },
                &mut planes,
            )
            .unwrap();
        gdi.select_object(source, Object::Bitmap(bitmap)).unwrap();
        assert_eq!(gdi.get_device_caps(source, DeviceCap::Planes as u32), Ok(3));
        assert_eq!(gdi.get_device_caps(source, DeviceCap::Colors as u32), Ok(8));
        let copy = gdi
            .create_compatible_bitmap(source, 9, 2, &mut compatible)
            .unwrap();
        assert_eq!(
            gdi.get_object(Object::Bitmap(copy)),
            Ok(ObjectInfo::Bitmap(info))
        );

        let red = ColorRef::rgb(255, 0, 0);
        let green = ColorRef::rgb(0, 255, 0);
        let blue = ColorRef::rgb(0, 0, 255);
        let yellow = ColorRef::rgb(255, 255, 0);
        assert_eq!(
            gdi.set_pixel(source, Point::new(8, 0), ColorRef::rgb(128, 127, 1)),
            Ok(red)
        );
        let pen = gdi.create_pen(green).unwrap();
        gdi.select_pen(source, pen).unwrap();
        gdi.set_rop2(source, Rop2::XOR_PEN).unwrap();
        gdi.move_to(source, Point::new(7, 0)).unwrap();
        gdi.line_to(source, Point::new(9, 0)).unwrap();
        let brush = gdi.create_solid_brush(blue).unwrap();
        gdi.select_brush(source, brush).unwrap();
        gdi.pat_blt(source, Rect::new(0, 1, 2, 2), Rop3::PATCOPY)
            .unwrap();
        assert_eq!(gdi.get_pixel(source, Point::new(7, 0)), Ok(green));
        assert_eq!(gdi.get_pixel(source, Point::new(8, 0)), Ok(yellow));

        let mono = gdi.create_ic(DeviceProfile::Hercules).unwrap();
        let mono = gdi.create_compatible_dc_from(mono).unwrap();
        assert_eq!(
            gdi.select_bitmap(mono, bitmap),
            Err(Error::InvalidParameter)
        );
        let screen = gdi.create_compatible_dc().unwrap();
        let rgb = gdi.create_bitmap(9, 2, &mut backing).unwrap();
        gdi.select_bitmap(screen, rgb).unwrap();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        gdi.bit_blt(
            recorder,
            Rect::new(0, 0, 9, 2),
            source,
            Point::default(),
            Rop3::SRCCOPY,
        )
        .unwrap();

        let mut packed = [0; 24];
        gdi.get_bitmap_bits(bitmap, &mut packed).unwrap();
        assert_eq!(
            packed,
            [
                0, 0xff, 0x5a, 0xa5, 0, 0x7f, 0x5a, 0xa5, 1, 0xff, 0x5a, 0xa5, 0, 0x7f, 0x5a,
                0xa5, 0, 0x7f, 0x5a, 0xa5, 0xc0, 0x7f, 0x5a, 0xa5,
            ]
        );
        gdi.delete_dc(source).unwrap();
        assert_eq!(gdi.delete_packed_bitmap(bitmap).unwrap(), packed);
        let file = gdi.close_metafile(recorder).unwrap();
        gdi.play_metafile(screen, file).unwrap();
        assert_eq!(
            &gdi.bitmap_pixels(rgb).unwrap()[7..11],
            &[green.raw(), yellow.raw(), blue.raw(), blue.raw()]
        );

        gdi.select_bitmap(screen, copy).unwrap();
        gdi.set_pixel(mono, Point::default(), ColorRef::WHITE)
            .unwrap();
        gdi.set_background_color(screen, ColorRef::rgb(128, 127, 1))
            .unwrap();
        gdi.bit_blt(
            screen,
            Rect::new(0, 0, 1, 1),
            mono,
            Point::default(),
            Rop3::SRCCOPY,
        )
        .unwrap();
        assert_eq!(gdi.bitmap_pixels(copy).unwrap()[0], red.raw());
        let mut encoded = [0; 12];
        assert_eq!(gdi.get_bitmap_bits(copy, &mut encoded), Ok(12));
        assert_eq!(encoded, [0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn packed_monochrome_bitmap_can_back_a_hercules_display_dc() {
        let mut bytes = [0; 90 * 348];
        bytes[0] = 0x40;
        let mut gdi = Gdi::new();
        let bitmap = gdi
            .create_packed_bitmap(720, 348, 1, 1, &mut bytes)
            .unwrap();
        let dc = gdi
            .create_dc(crate::DeviceProfile::Hercules, bitmap)
            .unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(1, 0)), Ok(ColorRef::WHITE));
        assert_eq!(
            gdi.set_pixel(dc, Point::new(1, 0), ColorRef::rgb(255, 0, 0)),
            Ok(ColorRef::BLACK)
        );
        assert_eq!(
            gdi.set_pixel(dc, Point::new(0, 1), ColorRef::rgb(255, 127, 0)),
            Ok(ColorRef::WHITE)
        );
        gdi.delete_dc(dc).unwrap();
        let bytes = gdi.delete_packed_bitmap(bitmap).unwrap();
        assert_eq!(bytes[0], 0);
        assert_eq!(bytes[90], 0x80);
    }

    #[test]
    fn packed_monochrome_bits_preserve_row_order_and_clip_byte_counts() {
        let mut pixels = [0; 18];
        let mut gdi = Gdi::new();
        let info = BitmapInfo::new(9, 2, 1).unwrap();
        assert_eq!(info.width_bytes, 2);
        let bitmap = gdi
            .create_bitmap_indirect(info, Some(&[0x80, 0x8f, 0x40, 0x7f]), &mut pixels)
            .unwrap();
        assert_eq!(
            gdi.get_object(Object::Bitmap(bitmap)),
            Ok(ObjectInfo::Bitmap(info))
        );
        let mut bytes = [0xa5; 6];
        assert_eq!(gdi.bitmap_bits(bitmap, BitmapBits::Read(&mut bytes)), Ok(4));
        assert_eq!(bytes, [0x80, 0x80, 0x40, 0x00, 0xa5, 0xa5]);

        assert_eq!(gdi.bitmap_bits(bitmap, BitmapBits::Write(&[0x20])), Ok(1));
        let pixels = gdi.bitmap_pixels(bitmap).unwrap();
        assert_eq!(pixels[0], 0);
        for index in [2, 8, 10] {
            assert_eq!(pixels[index], ColorRef::WHITE.raw());
        }
        let mut prefix = [0; 3];
        assert_eq!(gdi.get_bitmap_bits(bitmap, &mut prefix), Ok(3));
        assert_eq!(prefix, [0x20, 0x80, 0x40]);
    }

    #[test]
    fn packed_rgb_and_partial_get_object_copy_use_native_32_bit_descriptors() {
        let mut pixels = [0; 2];
        let mut gdi = Gdi::new();
        let info = BitmapInfo::new(1, 2, 24).unwrap();
        assert_eq!(info.width_bytes, 4);
        let bitmap = gdi
            .create_bitmap_indirect(
                info,
                Some(&[0x12, 0x34, 0x56, 0xfe, 9, 8, 7, 0xfd]),
                &mut pixels,
            )
            .unwrap();
        assert_eq!(
            gdi.bitmap_pixels(bitmap),
            Ok([0x00563412, 0x00070809].as_slice())
        );
        assert_eq!(gdi.set_bitmap_bits(bitmap, &[0x21, 0x43]), Ok(2));
        let mut bytes = [0; 8];
        assert_eq!(gdi.get_bitmap_bits(bitmap, &mut bytes), Ok(8));
        assert_eq!(bytes, [0x21, 0x43, 0x56, 0, 9, 8, 7, 0]);

        let mut info_bytes = [0x99; 28];
        assert_eq!(
            gdi.get_object_bytes(Object::Bitmap(bitmap), &mut info_bytes),
            Ok(28)
        );
        assert_eq!(info_bytes[12..16], 4u32.to_le_bytes());
        assert_eq!(info_bytes[20..24], 24u32.to_le_bytes());
        assert_eq!(info_bytes[24..], [0; 4]);

        let mut pen_bytes = [0xff; 6];
        let color = ColorRef::rgb(10, 20, 30);
        let pen = LogPen {
            width: Point::new(1, 70_000),
            ..LogPen::solid(color)
        };
        let handle = gdi.create_pen_indirect(pen).unwrap();
        assert_eq!(
            gdi.get_object(Object::Pen(handle)),
            Ok(ObjectInfo::Pen(pen))
        );
        assert_eq!(
            gdi.get_object_bytes(Object::Pen(handle), &mut pen_bytes),
            Ok(6)
        );
        assert_eq!(pen_bytes, [0, 0, 0, 0, 1, 0]);
        let dashed = LogPen {
            style: PenStyle::Dash,
            ..pen
        };
        let handle = gdi.create_pen_indirect(dashed).unwrap();
        assert_eq!(
            gdi.get_object(Object::Pen(handle)),
            Ok(ObjectInfo::Pen(dashed))
        );

        let font = LogFont {
            height: -70_000,
            ..LogFont::default()
        }
        .with_face(b"Example")
        .unwrap();
        let handle = gdi.create_font_indirect(&font).unwrap();
        assert_eq!(
            gdi.get_object(Object::Font(handle)),
            Ok(ObjectInfo::Font(font))
        );
        let mut bytes = [0xee; 96];
        assert_eq!(
            gdi.get_object_bytes(Object::Font(handle), &mut bytes),
            Ok(84)
        );
        assert_eq!(&bytes[..4], &(-70_000i32).to_le_bytes());
        assert_eq!(&bytes[52..60], b"Example\0");
        assert_eq!(&bytes[84..], &[0xee; 12]);
    }

    #[test]
    fn indirect_patterns_keep_logical_source_and_copy_the_top_left_tile() {
        let mut source = [0; 9 * 9];
        let mut destination = [0; 9];
        let mut gdi = Gdi::new();
        let bitmap = gdi
            .create_bitmap_indirect(
                BitmapInfo::new(9, 9, 1).unwrap(),
                Some(&[0xaa; 18]),
                &mut source,
            )
            .unwrap();
        let brush = LogBrush::pattern(bitmap);
        let patterned = gdi.create_brush_indirect(brush).unwrap();
        gdi.delete_bitmap(bitmap).unwrap();
        assert_eq!(
            gdi.get_object(Object::Brush(patterned)),
            Ok(ObjectInfo::Brush(brush))
        );
        let canvas = gdi.create_bitmap(9, 1, &mut destination).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        gdi.select_bitmap(dc, canvas).unwrap();
        gdi.select_pen(dc, PenHandle::NULL).unwrap();
        gdi.select_brush(dc, patterned).unwrap();
        gdi.set_text_color(dc, ColorRef::rgb(1, 0, 0)).unwrap();
        gdi.set_background_color(dc, ColorRef::rgb(2, 0, 0))
            .unwrap();
        gdi.pat_blt(dc, Rect::new(0, 0, 9, 1), Rop3::PATCOPY)
            .unwrap();
        assert_eq!(
            gdi.bitmap_pixels(canvas),
            Ok([2, 1, 2, 1, 2, 1, 2, 1, 2].as_slice())
        );

        let hollow = LogBrush {
            style: BrushStyle::Hollow,
            color: ColorRef::WHITE,
            hatch: 70_000,
        };
        let handle = gdi.create_brush_indirect(hollow).unwrap();
        assert_eq!(
            gdi.get_object(Object::Brush(handle)),
            Ok(ObjectInfo::Brush(hollow))
        );
        gdi.select_brush(dc, handle).unwrap();
        gdi.pat_blt(dc, Rect::new(0, 0, 9, 1), Rop3::PATCOPY)
            .unwrap();
        assert_eq!(
            gdi.bitmap_pixels(canvas),
            Ok([2, 1, 2, 1, 2, 1, 2, 1, 2].as_slice())
        );
    }

    #[test]
    fn enum_objects_uses_compudata_monochrome_order_and_callback_results() {
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let mut count = 0;
        let result = gdi.enum_objects(dc, EnumObjectKind::Pen, |info| {
            let ObjectInfo::Pen(pen) = info else {
                panic!("pen required")
            };
            assert_eq!(pen.style as u32, count / 2);
            assert_eq!(
                pen.color,
                if count & 1 == 0 {
                    ColorRef::BLACK
                } else {
                    ColorRef::WHITE
                }
            );
            count += 1;
            -70_000
        });
        assert_eq!(result, Ok(-70_000));
        assert_eq!(count, 10);

        count = 0;
        let result = gdi.enum_objects(dc, EnumObjectKind::Brush, |info| {
            let ObjectInfo::Brush(brush) = info else {
                panic!("brush required")
            };
            if count < 5 {
                assert_eq!(brush.style, BrushStyle::Solid);
                let shade = [255, 192, 128, 64, 0][count as usize];
                assert_eq!(brush.color, ColorRef::rgb(shade, shade, shade));
            } else {
                assert_eq!(brush.style, BrushStyle::Hatched);
                assert_eq!(brush.hatch, 5 - ((count - 5) / 2) as u32);
            }
            count += 1;
            1
        });
        assert_eq!(result, Ok(1));
        assert_eq!(count, 17);

        count = 0;
        assert_eq!(
            gdi.enum_objects(dc, EnumObjectKind::Brush, |_| {
                count += 1;
                i32::from(count < 2)
            }),
            Ok(0)
        );
        assert_eq!(count, 2);
    }

    #[test]
    fn enum_objects_matches_every_oem_ega_callback_in_order() {
        let fixture = include_bytes!("../tests/fixtures/win101-oem-ega-objects.bin");
        let (pens, brushes) = fixture.split_at(400);
        let mut storage = [0; 6];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(1, 1, 3, 1, &mut storage).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();

        let mut expected = pens.chunks_exact(10);
        assert_eq!(
            gdi.enum_objects(dc, EnumObjectKind::Pen, |info| {
                let bytes = expected.next().unwrap();
                let word = |i| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
                assert_eq!(
                    info,
                    ObjectInfo::Pen(LogPen {
                        style: PenStyle::from_code(u32::from(word(0))).unwrap(),
                        width: Point::new(
                            i32::from(word(2) as i16),
                            i32::from(word(4) as i16)
                        ),
                        color: ColorRef::from_raw(u32::from_le_bytes(
                            bytes[6..].try_into().unwrap()
                        )),
                    })
                );
                -70_000
            }),
            Ok(-70_000)
        );
        assert_eq!(expected.len(), 0);

        let mut expected = brushes.chunks_exact(8);
        assert_eq!(
            gdi.enum_objects(dc, EnumObjectKind::Brush, |info| {
                let bytes = expected.next().unwrap();
                let brush = LogBrush {
                    style: match u16::from_le_bytes([bytes[0], bytes[1]]) {
                        0 => BrushStyle::Solid,
                        2 => BrushStyle::Hatched,
                        style => panic!("unexpected OEM brush style {style}"),
                    },
                    color: ColorRef::from_raw(u32::from_le_bytes(
                        bytes[2..6].try_into().unwrap(),
                    )),
                    hatch: u32::from(u16::from_le_bytes([bytes[6], bytes[7]])),
                };
                assert_eq!(info, ObjectInfo::Brush(brush));
                70_000
            }),
            Ok(70_000)
        );
        assert_eq!(expected.len(), 0);

        let mut callbacks = 0;
        assert_eq!(
            gdi.enum_objects(dc, EnumObjectKind::Brush, |_| {
                callbacks += 1;
                i32::from(callbacks != 127)
            }),
            Ok(0)
        );
        assert_eq!(callbacks, 127);
        gdi.select_default_bitmap(dc).unwrap();
        let mut callbacks = 0;
        gdi.enum_objects(dc, EnumObjectKind::Pen, |_| {
            callbacks += 1;
            1
        })
        .unwrap();
        assert_eq!(callbacks, 10);
    }
}
