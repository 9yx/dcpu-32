//! Temporarily disable and restore a device without releasing its DC.

use super::{device::ContextOutput, get, get_mut, BitmapStorage, Gdi};
use crate::{
    ColorRef, DcHandle, DeviceActivation, DeviceOpenMode, DeviceProfile, DeviceRequest, Error,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceLifecycleError<E> {
    Context(Error),
    Driver(E),
}

impl Gdi<'_> {
    /// Invoke the display driver's Disable operation and preserve the DC.
    pub fn death<E>(
        &mut self,
        dc: DcHandle,
        disable: impl FnOnce(DeviceProfile) -> Result<(), E>,
    ) -> Result<(), DeviceLifecycleError<E>> {
        let context = get(&self.contexts, dc.0).map_err(DeviceLifecycleError::Context)?;
        if context.output != ContextOutput::Display || context.suspended {
            return Err(DeviceLifecycleError::Context(Error::InvalidParameter));
        }
        if context.lock_depth != 0
            || self.contexts.iter().flatten().any(|entry| {
                entry.value.output == ContextOutput::DisplayView(dc) && entry.value.lock_depth != 0
            })
        {
            return Err(DeviceLifecycleError::Context(Error::InUse));
        }
        disable(context.profile).map_err(DeviceLifecycleError::Driver)?;
        get_mut(&mut self.contexts, dc.0)
            .map_err(DeviceLifecycleError::Context)?
            .suspended = true;
        Ok(())
    }

    /// Enable the same device using explicit data or the saved port environment.
    pub fn resurrection<E>(
        &mut self,
        dc: DcHandle,
        request: DeviceRequest<'_>,
        enable: impl FnOnce(Option<&[u8]>) -> Result<(), E>,
    ) -> Result<(), DeviceLifecycleError<E>> {
        self.resurrect_device_context(dc, request, |activation| {
            enable(activation.request.initialization)
        })
    }

    pub fn resurrect_device_context<E>(
        &mut self,
        dc: DcHandle,
        request: DeviceRequest<'_>,
        enable: impl FnOnce(DeviceActivation<'_>) -> Result<(), E>,
    ) -> Result<(), DeviceLifecycleError<E>> {
        use DeviceLifecycleError::{Context, Driver};
        let context = get(&self.contexts, dc.0).map_err(Context)?;
        if context.output != ContextOutput::Display
            || !context.suspended
            || context.profile != request.profile
        {
            return Err(Context(Error::InvalidParameter));
        }
        let bitmap = context.state.bitmap;
        enable(
            self.device_activation(DeviceOpenMode::Display, request)
                .map_err(Context)?,
        )
        .map_err(Driver)?;
        if let Some(bitmap) = bitmap.filter(|_| request.profile == DeviceProfile::Hercules) {
            let bitmap = get_mut(&mut self.bitmaps, bitmap.0).map_err(Context)?;
            // CDMAGDA Enable initializes the visible graphics page with 0x55.
            match &mut bitmap.storage {
                BitmapStorage::Pixels(pixels) => {
                    for pair in pixels[..bitmap.size.pixel_count()].chunks_exact_mut(2) {
                        pair.copy_from_slice(&[ColorRef::BLACK.raw(), ColorRef::WHITE.raw()]);
                    }
                }
                BitmapStorage::Packed(bytes) => {
                    let stride = bitmap.info.width_bytes as usize;
                    for row in bytes
                        .chunks_exact_mut(stride)
                        .take(bitmap.info.height as usize)
                    {
                        row[..bitmap.info.width as usize / 8].fill(0x55);
                    }
                }
                BitmapStorage::Discarded => return Err(Context(Error::InvalidHandle)),
            }
        }
        get_mut(&mut self.contexts, dc.0)
            .map_err(Context)?
            .suspended = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BitmapInfo, DeviceCap, Point, Rop2};

    #[test]
    fn display_views_share_the_surface_and_follow_the_owner_activation() {
        let mut pixels = [0; 2];
        let mut gdi = Gdi::new();
        let bitmap = gdi.create_bitmap(2, 1, &mut pixels).unwrap();
        let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
        let view = gdi.create_display_view(dc).unwrap();
        assert_eq!(gdi.create_display_view(view), Err(Error::InvalidParameter));
        assert_eq!(gdi.delete_dc(dc), Err(Error::InUse));
        assert_eq!(
            gdi.select_bitmap(view, bitmap),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            gdi.set_pixel(view, Point::default(), ColorRef::WHITE),
            Ok(ColorRef::WHITE)
        );
        assert_eq!(gdi.get_pixel(dc, Point::default()), Ok(ColorRef::WHITE));
        gdi.lock_dc(view).unwrap();
        assert_eq!(
            gdi.death(dc, |_| panic!()),
            Err::<(), DeviceLifecycleError<i32>>(DeviceLifecycleError::Context(Error::InUse))
        );
        gdi.unlock_dc(view).unwrap();
        gdi.death(dc, |_| Ok::<_, ()>(())).unwrap();
        assert_eq!(gdi.create_display_view(dc), Err(Error::InvalidParameter));
        assert_eq!(
            gdi.get_pixel(view, Point::default()),
            Err(Error::InvalidParameter)
        );
        gdi.resurrection(dc, DeviceRequest::new(DeviceProfile::MemoryRgb), |_| {
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(gdi.get_pixel(view, Point::default()), Ok(ColorRef::WHITE));
        gdi.delete_dc(view).unwrap();
        gdi.delete_dc(dc).unwrap();
    }

    #[test]
    fn disabled_display_retains_state_and_driver_errors_are_transactional() {
        let mut pixels = [0; 2];
        let mut gdi = Gdi::new();
        let bitmap = gdi.create_bitmap(2, 1, &mut pixels).unwrap();
        let dc = gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
        let white = ColorRef::WHITE;

        assert_eq!(
            gdi.death(dc, |_| Err(11)),
            Err(DeviceLifecycleError::Driver(11))
        );
        assert_eq!(gdi.set_pixel(dc, Point::default(), white), Ok(white));
        gdi.lock_dc(dc).unwrap();
        assert_eq!(
            gdi.death(dc, |_| panic!()),
            Err::<(), DeviceLifecycleError<i32>>(DeviceLifecycleError::Context(Error::InUse))
        );
        gdi.unlock_dc(dc).unwrap();
        gdi.death(dc, |profile| {
            assert_eq!(profile, DeviceProfile::MemoryRgb);
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(
            gdi.set_pixel(dc, Point::new(1, 0), white),
            Err(Error::InvalidParameter)
        );
        assert_eq!(gdi.get_device_caps(dc, 8), Ok(2));
        let request = DeviceRequest {
            initialization: Some(b"enable"),
            ..DeviceRequest::new(DeviceProfile::MemoryRgb)
        };
        assert_eq!(
            gdi.resurrection(dc, request, |_| Err(7)),
            Err(DeviceLifecycleError::Driver(7))
        );
        assert_eq!(
            gdi.get_pixel(dc, Point::default()),
            Err(Error::InvalidParameter)
        );
        gdi.resurrection(dc, request, |data| {
            assert_eq!(data, Some(b"enable".as_slice()));
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::default()), Ok(white));
        assert_eq!(gdi.set_pixel(dc, Point::new(1, 0), white), Ok(white));
    }

    #[test]
    fn hercules_resurrection_resets_raster_and_keeps_context_and_stride() {
        let mut pixels = [0xff; 92 * 348];
        let mut gdi = Gdi::new();
        let mut info = BitmapInfo::new(720, 348, 1).unwrap();
        info.width_bytes = 92;
        let bitmap = gdi
            .create_packed_bitmap_indirect(info, &mut pixels)
            .unwrap();
        let request = DeviceRequest {
            port: Some(b"/dev/hgc:"),
            initialization: Some(b"setup"),
            ..DeviceRequest::new(DeviceProfile::Hercules)
        };
        let dc = gdi.create_dc(request.profile, bitmap).unwrap();
        gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
        gdi.death(dc, |_| Ok::<_, ()>(())).unwrap();
        gdi.resurrect_device_context(dc, request, |activation| {
            assert_eq!(activation.mode, DeviceOpenMode::Display);
            assert_eq!(activation.request.port, Some(b"/dev/hgc".as_slice()));
            assert_eq!(activation.request.initialization, request.initialization);
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(gdi.rop2(dc), Ok(Rop2::XOR_PEN));
        assert_eq!(gdi.get_device_caps(dc, DeviceCap::Width as u32), Ok(720));
        assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::BLACK));
        assert_eq!(gdi.get_pixel(dc, Point::new(1, 0)), Ok(ColorRef::WHITE));
        gdi.delete_dc(dc).unwrap();
        for row in gdi.delete_packed_bitmap(bitmap).unwrap().chunks_exact(92) {
            assert_eq!(row[..90], [0x55; 90]);
            assert_eq!(row[90..], [0xff; 2]);
        }
    }
}
