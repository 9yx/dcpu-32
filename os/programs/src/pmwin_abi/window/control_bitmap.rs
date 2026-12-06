use dcpu32_gpi::{bitmap::{Bitmap, BitmapInfo, BitmapResource}, Rgb};

use super::alloc::vec::Vec;

pub(super) struct ControlBitmap {
    pub(super) info: BitmapInfo,
    colors: Vec<Rgb>,
    pixels: Vec<u8>,
}

impl ControlBitmap {
    pub(super) fn copy(resource: BitmapResource<'_>) -> Option<Self> {
        Self::copy_raster(resource.info, resource.pixels,
            resource.colors.iter().map(|&[blue, green, red]| Rgb::new(red, green, blue)))
    }

    fn copy_raster(info: BitmapInfo, raster: &[u8], palette: impl ExactSizeIterator<Item = Rgb>) -> Option<Self> {
        let mut colors = Vec::new();
        let mut pixels = Vec::new();
        colors.try_reserve_exact(palette.len()).ok()?;
        pixels.try_reserve_exact(raster.len()).ok()?;
        colors.extend(palette);
        pixels.extend_from_slice(raster);
        Some(Self { info, colors, pixels })
    }

    pub(super) fn from_bitmap(bitmap: &Bitmap<'_>) -> Option<Self> {
        let (raster, palette) = bitmap.raster();
        Self::copy_raster(bitmap.parameters(), raster, palette.iter().copied())
    }

    pub(super) fn view(&self) -> Option<Bitmap<'_>> {
        Bitmap::new(self.info, &self.colors, &self.pixels).ok()
    }
}
