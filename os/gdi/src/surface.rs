use crate::{BitmapInfo, ColorRef, DeviceProfile};

// EGAHIRES.DRV GDIINFO at 1:00C2 gives the three axis lengths and style step.
pub(crate) const EGA_PEN_ASPECT: [u8; 4] = [38, 48, 61, 122];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum RasterColors {
    Rgb,
    Monochrome,
    Ega,
}

impl RasterColors {
    pub(crate) fn for_format(planes: u32, bits_per_pixel: u32) -> Self {
        match (planes, bits_per_pixel) {
            (1, 1) => Self::Monochrome,
            (3, 1) => Self::Ega,
            _ => Self::Rgb,
        }
    }

    pub(crate) fn nearest_color(self, color: ColorRef) -> ColorRef {
        match self {
            Self::Rgb => color,
            Self::Monochrome => DeviceProfile::Hercules.nearest_color(color),
            Self::Ega => {
                // EGAHIRES.DRV ColorInfo uses the high bit of each component.
                let [red, green, blue, _] = color.raw().to_le_bytes();
                let realize = |component: u8| if component >= 128 { 255 } else { 0 };
                ColorRef::rgb(realize(red), realize(green), realize(blue))
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Planar {
    width: usize,
    stride: usize,
    plane_len: usize,
    rgb: bool,
}

impl Planar {
    pub(crate) fn from_info(info: BitmapInfo) -> Option<Self> {
        if !matches!((info.planes, info.bits_per_pixel), (1 | 3, 1)) {
            return None;
        }
        Some(Self::new(
            info.width as usize,
            info.height as usize,
            info.width_bytes as usize,
            info.planes == 3,
        ))
    }

    pub(crate) fn new(width: usize, height: usize, stride: usize, rgb: bool) -> Self {
        Self {
            width,
            stride,
            plane_len: stride * height,
            rgb,
        }
    }

    fn position(self, index: usize) -> (usize, u8) {
        let (row, column) = (index / self.width, index % self.width);
        (row * self.stride + column / 8, 0x80 >> (column % 8))
    }

    pub(crate) fn read(self, bytes: &[u8], index: usize) -> u32 {
        let (offset, mask) = self.position(index);
        let component = |plane: usize| {
            if bytes[offset + plane * self.plane_len] & mask != 0 {
                255
            } else {
                0
            }
        };
        let red = component(0);
        if self.rgb {
            ColorRef::rgb(red, component(1), component(2)).raw()
        } else {
            ColorRef::rgb(red, red, red).raw()
        }
    }

    fn write(self, bytes: &mut [u8], index: usize, color: u32) {
        let (offset, mask) = self.position(index);
        let [red, green, blue, _] = color.to_le_bytes();
        let mut write = |plane: usize, component: u8| {
            let cell = &mut bytes[offset + plane * self.plane_len];
            *cell = (*cell & !mask) | if component >= 128 { mask } else { 0 };
        };
        write(0, red);
        if self.rgb {
            write(1, green);
            write(2, blue);
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ReadPixels<'a> {
    Colors(&'a [u32]),
    Planes(Planar, &'a [u8]),
    PackedRgb(BitmapInfo, &'a [u8]),
}

impl ReadPixels<'_> {
    #[inline]
    pub(crate) fn read(self, index: usize) -> u32 {
        match self {
            Self::Colors(colors) => colors[index],
            Self::Planes(layout, bytes) => layout.read(bytes, index),
            Self::PackedRgb(info, bytes) => {
                let width = info.width as usize;
                let stride = info.width_bytes as usize;
                let pixel_bytes = info.bits_per_pixel as usize / 8;
                let offset = index / width * stride + index % width * pixel_bytes;
                ColorRef::rgb(bytes[offset], bytes[offset + 1], bytes[offset + 2]).raw()
            }
        }
    }
}

pub(crate) enum DrawPixels<'a> {
    Colors(&'a mut [u32]),
    Planes(Planar, &'a mut [u8]),
}

impl DrawPixels<'_> {
    #[inline]
    pub(crate) fn read(&self, index: usize) -> u32 {
        match self {
            Self::Colors(colors) => colors[index],
            Self::Planes(layout, bytes) => layout.read(bytes, index),
        }
    }

    #[inline]
    pub(crate) fn write(&mut self, index: usize, color: u32) {
        match self {
            Self::Colors(colors) => colors[index] = color,
            Self::Planes(layout, bytes) => layout.write(bytes, index, color),
        }
    }

    #[inline]
    pub(crate) fn update(&mut self, index: usize, draw: impl FnOnce(u32) -> u32) {
        match self {
            Self::Colors(colors) => colors[index] = draw(colors[index]),
            Self::Planes(layout, bytes) => {
                let color = draw(layout.read(bytes, index));
                layout.write(bytes, index, color);
            }
        }
    }
}

pub struct RasterView<'a> {
    width: u32,
    height: u32,
    pixels: ReadPixels<'a>,
}

impl<'a> RasterView<'a> {
    pub(crate) fn new(width: u32, height: u32, pixels: ReadPixels<'a>) -> Self {
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn row(&self, y: u32) -> Option<impl ExactSizeIterator<Item = ColorRef> + '_> {
        if y >= self.height {
            return None;
        }
        let width = self.width as usize;
        let start = y as usize * width;
        Some((start..start + width).map(|i| ColorRef::from_raw(self.pixels.read(i))))
    }
}
