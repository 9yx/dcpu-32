use super::{get, get_mut, BitmapStorage, Brush, Gdi};
use crate::{BitmapHandle, BitmapInfo, DcHandle, Error, Object};

impl<'a> Gdi<'a> {
    /// Create a bitmap in the reference context's raster format.
    /// The surface owner may reclaim an unselected discardable bitmap.
    pub fn compatible_bitmap(
        &mut self,
        dc: DcHandle,
        width: u32,
        height: u32,
        discardable: bool,
        storage: &'a mut [u32],
    ) -> Result<BitmapHandle, Error> {
        self.compatible_bitmap_storage(
            dc,
            width,
            height,
            discardable,
            BitmapStorage::Pixels(storage),
        )
    }

    fn compatible_bitmap_storage(
        &mut self,
        dc: DcHandle,
        width: u32,
        height: u32,
        discardable: bool,
        storage: BitmapStorage<'a>,
    ) -> Result<BitmapHandle, Error> {
        self.metafiles.reject_recording(dc)?;
        let context = get(&self.contexts, dc.0)?;
        if width == 0 || height == 0 {
            return Ok(BitmapHandle::STOCK_MONOCHROME);
        }
        let (planes, depth) = self.compatible_format(context)?;
        self.insert_bitmap(
            BitmapInfo::with_format(width, height, planes, depth)?,
            storage,
            discardable,
        )
    }

    pub fn create_discardable_bitmap(
        &mut self,
        dc: DcHandle,
        width: u32,
        height: u32,
        storage: &'a mut [u32],
    ) -> Result<BitmapHandle, Error> {
        self.compatible_bitmap(dc, width, height, true, storage)
    }

    /// Create a discardable DDB with the device's native byte layout.
    pub fn create_discardable_packed_bitmap(
        &mut self,
        dc: DcHandle,
        width: u32,
        height: u32,
        storage: &'a mut [u8],
    ) -> Result<BitmapHandle, Error> {
        self.compatible_bitmap_storage(dc, width, height, true, BitmapStorage::Packed(storage))
    }

    /// Return a reusable buffer when the application's pool cannot provide one.
    /// Contexts holding a selection, save or lock keep their backing storage.
    pub fn reclaim_packed_bitmap_storage(&mut self, minimum_bytes: usize) -> Option<&'a mut [u8]> {
        if minimum_bytes == 0 {
            return None;
        }
        let index = self.bitmaps.iter().position(|slot| {
            slot.as_ref().is_some_and(|entry| {
                entry.value.discardable
                    && matches!(&entry.value.storage, BitmapStorage::Packed(bytes) if bytes.len() >= minimum_bytes)
                    && self.ensure_unused(Object::Bitmap(BitmapHandle::from_raw(entry.id))).is_ok()
            })
        })?;
        let bitmap = &mut self.bitmaps[index].as_mut().unwrap().value;
        let BitmapStorage::Packed(bytes) =
            core::mem::replace(&mut bitmap.storage, BitmapStorage::Discarded)
        else {
            unreachable!();
        };
        Some(bytes)
    }

    /// Reclaim a bitmap's COLORREF storage. The caller can still delete its handle.
    pub fn discard_bitmap(&mut self, bitmap: BitmapHandle) -> Result<&'a mut [u32], Error> {
        self.ensure_unused(Object::Bitmap(bitmap))?;
        let bitmap = get_mut(&mut self.bitmaps, bitmap.0)?;
        if !bitmap.discardable || matches!(bitmap.storage, BitmapStorage::Packed(_)) {
            return Err(Error::InvalidParameter);
        }
        match core::mem::replace(&mut bitmap.storage, BitmapStorage::Discarded) {
            BitmapStorage::Pixels(pixels) => Ok(pixels),
            BitmapStorage::Discarded => Err(Error::InvalidHandle),
            BitmapStorage::Packed(_) => unreachable!(),
        }
    }

    /// Forget a non-stock brush's device alignment. The next selection
    /// realizes it at the destination context's configured brush origin.
    pub fn unrealize_object(&mut self, object: Object) -> Result<(), Error> {
        let Object::Brush(brush) = object else {
            return Err(Error::InvalidParameter);
        };
        if Self::stock_brush(brush).is_some() {
            return Err(Error::InvalidParameter);
        }
        self.ensure_unused(object)?;
        if let Some(alignment) = get_mut(&mut self.brushes, brush.0)?.paint.alignment() {
            *alignment = Brush::UNREALIZED;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        BackgroundMode, BrushHandle, ColorRef, DeviceProfile, Hatch, ObjectInfo, PenHandle, Point,
        Rect, Rop3,
    };

    #[test]
    fn discard_releases_pixels_but_preserves_the_bitmap_object() {
        let mut storage = [0x765432; 7];
        let mut permanent = [0; 4];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi
            .create_discardable_bitmap(dc, 2, 3, &mut storage)
            .unwrap();
        let ordinary = gdi
            .compatible_bitmap(dc, 2, 2, false, &mut permanent)
            .unwrap();
        assert_eq!(gdi.discard_bitmap(ordinary), Err(Error::InvalidParameter));

        gdi.select_bitmap(dc, bitmap).unwrap();
        assert_eq!(gdi.discard_bitmap(bitmap), Err(Error::InUse));
        gdi.save_dc(dc).unwrap();
        gdi.select_default_bitmap(dc).unwrap();
        assert_eq!(gdi.discard_bitmap(bitmap), Err(Error::InUse));
        gdi.restore_dc(dc, -1).unwrap();
        gdi.lock_dc(dc).unwrap();
        gdi.select_default_bitmap(dc).unwrap();
        assert_eq!(gdi.discard_bitmap(bitmap), Err(Error::InUse));
        gdi.unlock_dc(dc).unwrap();
        let pixels = gdi.discard_bitmap(bitmap).unwrap();
        assert_eq!(pixels, [0x765432; 7]);
        assert_eq!(gdi.discard_bitmap(bitmap), Err(Error::InvalidHandle));
        assert_eq!(gdi.select_bitmap(dc, bitmap), Err(Error::InvalidHandle));
        assert_eq!(gdi.bitmap_pixels(bitmap), Err(Error::InvalidHandle));
        assert_eq!(
            gdi.set_bitmap_pixels(bitmap, &[0; 6]),
            Err(Error::InvalidHandle)
        );
        let mut packed = [15; 9];
        assert_eq!(
            gdi.get_bitmap_bits(bitmap, &mut packed),
            Err(Error::InvalidHandle)
        );
        assert_eq!(packed, [15; 9]);
        assert_eq!(gdi.bitmap_dimensions(bitmap), Ok((2, 3)));
        assert_eq!(
            gdi.get_object(Object::Bitmap(bitmap)),
            Err(Error::InvalidHandle)
        );
        gdi.delete_object(Object::Bitmap(bitmap)).unwrap();
        assert_eq!(gdi.bitmap_dimensions(bitmap), Err(Error::InvalidHandle));
        let replacement = gdi.compatible_bitmap(dc, 1, 1, true, pixels).unwrap();
        assert_ne!(replacement, bitmap);
        gdi.discard_bitmap(replacement).unwrap();
        assert!(gdi.delete_bitmap(replacement).unwrap().is_empty());
    }

    #[test]
    fn reclaim_packed_bitmap_skips_live_and_permanent_storage() {
        let mut ordinary = [0x31; 8];
        let mut short = [0x42; 6];
        let mut cached = [0xa5, 0x5b, 0xc8, 0xf1, 0xa5, 0x5b, 0xc8, 0xf1];
        let mut gdi = Gdi::new();
        let info = gdi.create_ic(DeviceProfile::Hercules).unwrap();
        let dc = gdi.create_compatible_dc_from(info).unwrap();
        let ordinary = gdi.create_packed_bitmap(5, 4, 1, 1, &mut ordinary).unwrap();
        gdi.create_discardable_packed_bitmap(info, 5, 3, &mut short)
            .unwrap();
        let bitmap = gdi
            .create_discardable_packed_bitmap(info, 5, 4, &mut cached)
            .unwrap();
        assert_eq!(
            gdi.create_discardable_packed_bitmap(info, 0, 4, &mut []),
            Ok(BitmapHandle::STOCK_MONOCHROME)
        );
        assert!(gdi.reclaim_packed_bitmap_storage(0).is_none());
        assert!(gdi.reclaim_packed_bitmap_storage(9).is_none());
        assert_eq!(gdi.discard_bitmap(bitmap), Err(Error::InvalidParameter));

        gdi.select_bitmap(dc, bitmap).unwrap();
        assert!(gdi.reclaim_packed_bitmap_storage(8).is_none());
        gdi.save_dc(dc).unwrap();
        gdi.select_default_bitmap(dc).unwrap();
        assert!(gdi.reclaim_packed_bitmap_storage(8).is_none());
        gdi.restore_dc(dc, -1).unwrap();
        gdi.lock_dc(dc).unwrap();
        gdi.select_default_bitmap(dc).unwrap();
        assert!(gdi.reclaim_packed_bitmap_storage(8).is_none());
        gdi.unlock_dc(dc).unwrap();

        let reused = gdi.reclaim_packed_bitmap_storage(8).unwrap();
        assert_eq!(*reused, [0xa5, 0x5b, 0xc8, 0xf1, 0xa5, 0x5b, 0xc8, 0xf1]);
        assert!(gdi.reclaim_packed_bitmap_storage(8).is_none());
        assert_eq!(gdi.select_bitmap(dc, bitmap), Err(Error::InvalidHandle));
        let mut output = [0; 8];
        assert_eq!(
            gdi.get_bitmap_bits(bitmap, &mut output),
            Err(Error::InvalidHandle)
        );
        assert_eq!(
            gdi.get_object(Object::Bitmap(bitmap)),
            Err(Error::InvalidHandle)
        );
        assert_eq!(gdi.get_bitmap_bits(ordinary, &mut output), Ok(8));
        assert_eq!(output, [0x31; 8]);
        gdi.delete_object(Object::Bitmap(bitmap)).unwrap();
        let replacement = gdi.create_packed_bitmap(5, 4, 1, 1, reused).unwrap();
        gdi.select_bitmap(dc, replacement).unwrap();
    }

    #[test]
    fn discardable_bitmap_matches_the_native_device_depth() {
        let mut storage = [0; 8];
        let mut gdi = Gdi::new();
        let dc = gdi.create_ic(DeviceProfile::Hercules).unwrap();
        let bitmap = gdi
            .create_discardable_bitmap(dc, 4, 2, &mut storage)
            .unwrap();
        assert_eq!(
            gdi.get_object(Object::Bitmap(bitmap)),
            Ok(ObjectInfo::Bitmap(BitmapInfo::new(4, 2, 1).unwrap()))
        );
        assert_eq!(gdi.discard_bitmap(bitmap).unwrap().len(), 8);
    }

    #[test]
    fn unrealize_resets_the_cached_brush_origin_on_the_next_selection() {
        let mut storage = [0; 4 * 3];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(4, 3, &mut storage).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        let hatch = gdi
            .create_hatch_brush(Hatch::Vertical, ColorRef::WHITE)
            .unwrap();
        let brush = Object::Brush(hatch);

        assert_eq!(
            gdi.unrealize_object(Object::Brush(BrushHandle::WHITE)),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            gdi.unrealize_object(Object::Pen(PenHandle::BLACK)),
            Err(Error::InvalidParameter)
        );
        gdi.select_brush(dc, hatch).unwrap();
        assert_eq!(gdi.unrealize_object(brush), Err(Error::InUse));
        gdi.save_dc(dc).unwrap();
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        assert_eq!(gdi.unrealize_object(brush), Err(Error::InUse));
        gdi.restore_dc(dc, -1).unwrap();

        gdi.set_brush_origin(dc, Point::new(2, 0)).unwrap();
        gdi.pat_blt(dc, Rect::new(0, 0, 4, 1), Rop3::PATCOPY)
            .unwrap();
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        gdi.select_brush(dc, hatch).unwrap();
        gdi.pat_blt(dc, Rect::new(0, 1, 4, 2), Rop3::PATCOPY)
            .unwrap();
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        gdi.unrealize_object(brush).unwrap();
        gdi.select_brush(dc, hatch).unwrap();
        gdi.pat_blt(dc, Rect::new(0, 2, 4, 3), Rop3::PATCOPY)
            .unwrap();

        let pixels = gdi.bitmap_pixels(bitmap).unwrap();
        assert_eq!(&pixels[..4], &[0xffffff, 0, 0, 0]);
        assert_eq!(&pixels[4..8], &[0xffffff, 0, 0, 0]);
        assert_eq!(&pixels[8..], &[0, 0, 0xffffff, 0]);
    }

    #[test]
    fn unrealize_forgets_both_hercules_hatch_backgrounds() {
        let mut pixels = [0; 8 * 3];
        let mut gdi = Gdi::new();
        let info = gdi.create_ic(DeviceProfile::Hercules).unwrap();
        let dc = gdi.create_compatible_dc_from(info).unwrap();
        let bitmap = gdi.create_compatible_bitmap(dc, 8, 3, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_dc_origin(dc, Point::new(2, 0)).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
        let hatch = gdi
            .create_hatch_brush(Hatch::Vertical, ColorRef::WHITE)
            .unwrap();
        gdi.set_brush_origin(dc, Point::new(1, 0)).unwrap();
        gdi.select_brush(dc, hatch).unwrap();
        gdi.pat_blt(dc, Rect::new(-2, 0, 6, 1), Rop3::PATCOPY)
            .unwrap();

        gdi.set_brush_origin(dc, Point::new(3, 0)).unwrap();
        gdi.set_background_color(dc, ColorRef::WHITE).unwrap();
        gdi.set_brush_origin(dc, Point::new(6, 0)).unwrap();
        gdi.set_background_color(dc, ColorRef::rgb(255, 255, 0))
            .unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
        gdi.pat_blt(dc, Rect::new(-2, 1, 6, 2), Rop3::PATCOPY)
            .unwrap();
        let mut realized = gdi.brush(hatch).unwrap();
        assert_eq!(
            realized.alignment().unwrap(),
            &[None, Some(Point::new(1, 0)), Some(Point::new(3, 0))]
        );

        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        gdi.unrealize_object(Object::Brush(hatch)).unwrap();
        assert_eq!(gdi.brush(hatch).unwrap().alignment().unwrap(), &[None; 3]);
        let region = gdi.create_rect_rgn(Rect::new(-2, 2, 6, 3)).unwrap();
        gdi.fill_rgn(dc, region, hatch).unwrap();
        assert_eq!(gdi.select_brush(dc, hatch), Ok(BrushHandle::WHITE));
        assert_eq!(
            gdi.brush(hatch).unwrap().alignment().unwrap(),
            &[None, Some(Point::new(6, 0)), None]
        );

        let rows = gdi.bitmap_pixels(bitmap).unwrap();
        assert_eq!(&rows[..8], &[0, 0, 0, 0, 0, 0xffffff, 0, 0]);
        assert_eq!(&rows[8..16], &rows[..8]);
        assert_eq!(&rows[16..], &[0, 0, 0xffffff, 0, 0, 0, 0, 0]);
    }
}
