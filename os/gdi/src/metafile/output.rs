use crate::surface::{DrawPixels, RasterView};
use crate::{ColorRef, DcHandle, Error, Gdi};

/// Device operations during replay receive the destination surface as it
/// exists at the current record. A device can start a new raster page without
/// changing any of the selected DC objects or the replay stack.
pub type MetafileDevice<'a> =
    dyn FnMut(&mut MetafileOutput<'_, '_>, u32, &[u8]) -> Result<(), Error> + 'a;

pub struct MetafileOutput<'g, 'storage> {
    pub(super) gdi: &'g mut Gdi<'storage>,
    pub(super) dc: DcHandle,
}

impl MetafileOutput<'_, '_> {
    pub fn dc(&self) -> DcHandle {
        self.dc
    }

    pub fn raster(&self) -> Result<RasterView<'_>, Error> {
        let target = self.gdi.target(self.dc)?;
        let size = self.gdi.size(target);
        Ok(RasterView::new(
            size.width as u32,
            size.height as u32,
            self.gdi.pixels(target),
        ))
    }

    /// Reset the entire device surface in physical pixels, outside app clipping.
    pub fn clear(&mut self, color: ColorRef) -> Result<(), Error> {
        let target = self.gdi.target(self.dc)?;
        let size = self.gdi.size(target);
        let count = size.width as usize * size.height as usize;
        let color = self
            .gdi
            .dc_raster_profile(self.dc)?
            .nearest_color(color)
            .raw();
        match self.gdi.pixels_mut(target) {
            DrawPixels::Colors(pixels) => pixels[..count].fill(color),
            mut packed @ DrawPixels::Planes(..) => {
                for index in 0..count {
                    packed.write(index, color);
                }
            }
        }
        Ok(())
    }

    pub fn query_abort(&self, status: i32) -> Result<bool, Error> {
        self.gdi.query_abort(self.dc, status)
    }
}
