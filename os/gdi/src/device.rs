//! Device capabilities and output versus information contexts.

use super::{get, BitmapStorage, Context, Gdi};
use crate::environment::port_name;
use crate::surface::{RasterColors, EGA_PEN_ASPECT};
use crate::{BitmapHandle, ColorRef, DcHandle, DeviceLifecycleError, DeviceMetrics, Error, Point};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum DeviceProfile {
    MemoryRgb,
    Hercules,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceTarget {
    Bitmap(BitmapHandle),
    Information,
    /// A reference DC supplies the driver and metrics. With no reference,
    /// use the driver in the request and its default metrics.
    Compatible(Option<DcHandle>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DriverColor {
    pub logical: ColorRef,
    pub physical: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceRequest<'a> {
    pub profile: DeviceProfile,
    pub port: Option<&'a [u8]>,
    pub device_name: Option<&'a [u8]>,
    pub initialization: Option<&'a [u8]>,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeviceOpenMode {
    Display,
    Information,
}

/// Backend request after resolving the device, port and initialization data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceActivation<'a> {
    pub mode: DeviceOpenMode,
    pub request: DeviceRequest<'a>,
}

impl DeviceRequest<'_> {
    pub const fn new(profile: DeviceProfile) -> Self {
        Self {
            profile,
            port: None,
            device_name: None,
            initialization: None,
        }
    }

    /// Resolve the built-in display, named DISPLAY by OEM GDI.
    pub fn from_driver_name(name: &[u8]) -> Result<Self, Error> {
        if name.eq_ignore_ascii_case(b"DISPLAY") || name.eq_ignore_ascii_case(b"CDMAGDA") {
            Ok(Self::new(DeviceProfile::Hercules))
        } else {
            Err(Error::InvalidParameter)
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ContextOutput {
    Memory { default_bits: u32 },
    Display,
    DisplayView(DcHandle),
    Information,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum DeviceCap {
    DriverVersion = 0,
    Technology = 2,
    WidthMm = 4,
    HeightMm = 6,
    Width = 8,
    Height = 10,
    BitsPixel = 12,
    Planes = 14,
    Brushes = 16,
    Pens = 18,
    Markers = 20,
    Fonts = 22,
    Colors = 24,
    DeviceSize = 26,
    Curves = 28,
    Lines = 30,
    Polygons = 32,
    Text = 34,
    Clipping = 36,
    Raster = 38,
    AspectX = 40,
    AspectY = 42,
    AspectDiagonal = 44,
    LogicalDpiX = 88,
    LogicalDpiY = 90,
}

// CDMAGDA.DRV segment 1:010A, returned by ENABLE's GDIINFO query.
// GetDeviceCaps reads a signed word at the requested byte offset.
const HERCULES_CAPS: [u16; 52] = [
    0x0100, 1, 240, 140, 720, 348, 1, 1, 77, 10, 0, 0, 2, 34, 0, 34, 8, 0x2004, 0, 1, 11, 16, 19,
    38, 2400, 1400, 720, 0xfea4, 24000, 14000, 720, 0xfea4, 1500, 850, 1143, 0xfe46, 15000, 8500,
    1143, 0xfe46, 3456, 5040, 83, 0xff23, 96, 72, 4, 0, 0, 0, 0, 0,
];

impl DeviceProfile {
    pub fn nearest_color(self, color: ColorRef) -> ColorRef {
        match self {
            Self::MemoryRgb => color,
            Self::Hercules => {
                // The OEM ColorInfo sums three channels with equal weight.
                let [r, g, b, _] = color.raw().to_le_bytes();
                if u32::from(r) + u32::from(g) + u32::from(b) >= 382 {
                    ColorRef::WHITE
                } else {
                    ColorRef::BLACK
                }
            }
        }
    }

    pub fn metrics(self) -> Option<DeviceMetrics> {
        match self {
            Self::Hercules => {
                let value = |item: DeviceCap| i32::from(HERCULES_CAPS[item as usize / 2]);
                DeviceMetrics::new(
                    Point::new(value(DeviceCap::Width), value(DeviceCap::Height)),
                    Point::new(value(DeviceCap::WidthMm), value(DeviceCap::HeightMm)),
                )
                .ok()
            }
            Self::MemoryRgb => None,
        }
    }
}

impl Gdi<'_> {
    pub fn create_dc(
        &mut self,
        device: DeviceProfile,
        bitmap: BitmapHandle,
    ) -> Result<DcHandle, Error> {
        self.internal_create_dc(device, DeviceTarget::Bitmap(bitmap))
    }

    pub fn create_ic(&mut self, device: DeviceProfile) -> Result<DcHandle, Error> {
        self.internal_create_dc(device, DeviceTarget::Information)
    }

    /// Give a window fresh drawing state on an already opened display surface.
    /// The owner DC controls driver activation and outlives its views.
    pub fn create_display_view(&mut self, display: DcHandle) -> Result<DcHandle, Error> {
        self.acquire_display_view(display, None)
    }

    /// Reissue a cached handle only in the display namespace that retired it.
    pub fn acquire_display_view(
        &mut self,
        display: DcHandle,
        preferred: Option<DcHandle>,
    ) -> Result<DcHandle, Error> {
        let context = get(&self.contexts, display.0)?;
        if context.output != ContextOutput::Display || context.suspended {
            return Err(Error::InvalidParameter);
        }
        let cached = preferred.and_then(|dc| {
            self.cached_views.iter().position(|entry| *entry == Some((display, dc)))
        });
        let dc = self.allocate_context(
            context.metrics, context.profile, ContextOutput::DisplayView(display),
            context.state.bitmap, cached.and(preferred),
        )?;
        if let Some(slot) = cached {
            self.cached_views[slot] = None;
        }
        Ok(dc)
    }

    /// Drop drawing state and references while retaining the HDC for reacquisition.
    pub fn cache_display_view(&mut self, dc: DcHandle) -> Result<(), Error> {
        let ContextOutput::DisplayView(display) = get(&self.contexts, dc.0)?.output else {
            return Err(Error::InvalidParameter);
        };
        self.delete_dc(dc)?;
        let slot = self.cached_views.iter().position(Option::is_none)
            .unwrap_or(self.cached_views.len() - 1);
        self.cached_views[..=slot].rotate_right(1);
        self.cached_views[0] = Some((display, dc));
        Ok(())
    }

    pub fn internal_create_dc(
        &mut self,
        device: DeviceProfile,
        target: DeviceTarget,
    ) -> Result<DcHandle, Error> {
        self.create_device_context(DeviceRequest::new(device), target, |_| Ok(()))
    }

    /// Open a context using explicit initialization bytes or the saved port
    /// environment. The backend sees the bytes after validating the request.
    pub fn create_device_context(
        &mut self,
        request: DeviceRequest<'_>,
        target: DeviceTarget,
        initialize: impl FnOnce(Option<&[u8]>) -> Result<(), Error>,
    ) -> Result<DcHandle, Error> {
        self.open_device_context(request, target, |activation| {
            initialize(activation.request.initialization)
        })
        .map_err(|error| match error {
            DeviceLifecycleError::Context(error) | DeviceLifecycleError::Driver(error) => error,
        })
    }

    /// InternalCreateDC modes. An information request queries the device,
    /// a display request enables drawing, and a compatible DC is local.
    pub fn open_device_context<E>(
        &mut self,
        request: DeviceRequest<'_>,
        target: DeviceTarget,
        activate: impl FnOnce(DeviceActivation<'_>) -> Result<(), E>,
    ) -> Result<DcHandle, DeviceLifecycleError<E>> {
        use DeviceLifecycleError::{Context, Driver};
        let device = request.profile;
        let metrics = device.metrics();
        let (mode, output, bitmap) = match target {
            DeviceTarget::Bitmap(bitmap) => {
                self.check_bitmap_use(bitmap, None, device)
                    .map_err(Context)?;
                if let Some(metrics) = metrics {
                    let (width, height) = self.bitmap_dimensions(bitmap).map_err(Context)?;
                    if (width, height) != (metrics.pixels().x as u32, metrics.pixels().y as u32) {
                        return Err(Context(Error::InvalidParameter));
                    }
                }
                (
                    DeviceOpenMode::Display,
                    ContextOutput::Display,
                    Some(bitmap),
                )
            }
            DeviceTarget::Information => (
                DeviceOpenMode::Information,
                ContextOutput::Information,
                None,
            ),
            DeviceTarget::Compatible(reference) => {
                let (device, metrics) = if let Some(reference) = reference {
                    self.metafiles
                        .reject_recording(reference)
                        .map_err(Context)?;
                    let context = get(&self.contexts, reference.0).map_err(Context)?;
                    (context.profile, context.metrics)
                } else {
                    (device, metrics)
                };
                return self
                    .new_context(
                        metrics,
                        device,
                        ContextOutput::Memory { default_bits: 1 },
                        None,
                    )
                    .map_err(Context);
            }
        };
        self.check_context_capacity().map_err(Context)?;
        activate(self.device_activation(mode, request).map_err(Context)?).map_err(Driver)?;
        let dc = self
            .new_context(metrics, device, output, bitmap)
            .map_err(Context)?;
        if let Some(bitmap) = bitmap.filter(|bitmap| {
            device == DeviceProfile::Hercules
                && matches!(self.bitmap_storage(*bitmap), Ok(BitmapStorage::Pixels(_)))
        }) {
            // The caller's host storage contains COLORREFs. A display surface
            // realizes them before its first operation, preserving ownership.
            for stored in self.bitmap_pixels_mut(bitmap).map_err(Context)? {
                *stored = device.nearest_color(ColorRef::from_raw(*stored)).raw();
            }
        }
        Ok(dc)
    }

    pub(super) fn device_activation<'b>(
        &'b self,
        mode: DeviceOpenMode,
        request: DeviceRequest<'b>,
    ) -> Result<DeviceActivation<'b>, Error> {
        let port = request.port.map(port_name).transpose()?;
        if port.is_some_and(|port| port.starts_with(b" ") || port.ends_with(b" ")) {
            return Err(Error::InvalidParameter);
        }
        let initialization = match request.initialization {
            Some(bytes) => Some(bytes),
            None => self.environment_for_device(request.port, request.device_name)?,
        };
        Ok(DeviceActivation {
            mode,
            request: DeviceRequest {
                port,
                initialization,
                ..request
            },
        })
    }

    pub fn create_compatible_dc_from(&mut self, reference: DcHandle) -> Result<DcHandle, Error> {
        self.internal_create_dc(
            DeviceProfile::MemoryRgb,
            DeviceTarget::Compatible(Some(reference)),
        )
    }

    pub fn get_device_caps(&self, dc: DcHandle, index: u32) -> Result<i32, Error> {
        self.metafiles.reject_recording(dc)?;
        let context = get(&self.contexts, dc.0)?;
        if context.profile == DeviceProfile::Hercules {
            let index = index as usize;
            if index > 102 {
                return Ok(0);
            }
            let mut value = HERCULES_CAPS[index / 2];
            if index % 2 != 0 {
                value = value >> 8 | HERCULES_CAPS[index / 2 + 1] << 8;
            }
            return Ok(i32::from(value as i16));
        }
        let info = context
            .state
            .bitmap
            .map(|id| self.bitmap_info(id))
            .transpose()?;
        let metrics = context.metrics;
        let pixels = metrics.map(DeviceMetrics::pixels).unwrap_or_else(|| {
            info.map_or(Point::new(1, 1), |info| {
                Point::new(info.width as i32, info.height as i32)
            })
        });
        let size = metrics.map_or_else(Point::default, DeviceMetrics::millimeters);
        let bits = info.map_or(32, |info| info.bits_per_pixel);
        let planes = info.map_or(1, |info| info.planes);
        let result = match index {
            0 => 0x100,
            40 | 42 | 44 | 46 if (planes, bits) == (3, 1) => {
                i32::from(EGA_PEN_ASPECT[(index as usize - 40) / 2])
            }
            2 | 36 | 38 | 40 | 42 => 1,
            4 => size.x,
            6 => size.y,
            8 => pixels.x,
            10 => pixels.y,
            12 => bits as i32,
            14 => planes as i32,
            24 => match (planes, bits) {
                (1, 1) => 2,
                (3, 1) => 8,
                _ => -1,
            },
            28 => 0x8b,   // circles, pies, ellipses and interiors
            30 => 2,      // polylines
            32 => 0x8,    // polygons
            34 => 0x2004, // text scaling and raster fonts
            88 | 90 if size.x != 0 => {
                let (dots, mm) = if index == 88 {
                    (pixels.x, size.x)
                } else {
                    (pixels.y, size.y)
                };
                let numerator = i64::from(dots) * 254;
                let denominator = i64::from(mm) * 10;
                i32::try_from((numerator + denominator / 2) / denominator)
                    .map_err(|_| Error::Overflow)?
            }
            _ => 0,
        };
        Ok(result)
    }

    pub fn get_nearest_color(&self, dc: DcHandle, color: ColorRef) -> Result<ColorRef, Error> {
        Ok(self.dm_color_info(dc, color)?.logical)
    }

    pub fn dm_color_info(&self, dc: DcHandle, requested: ColorRef) -> Result<DriverColor, Error> {
        self.metafiles.reject_recording(dc)?;
        let logical = self.dc_raster_profile(dc)?.nearest_color(requested);
        // In CDMAGDA both the physical DWORD and returned RGB value use
        // 00ffffff for white and 00000000 for black.
        Ok(DriverColor {
            logical,
            physical: logical.raw(),
        })
    }

    pub(crate) fn dc_raster_profile(&self, dc: DcHandle) -> Result<RasterColors, Error> {
        self.raster_profile(get(&self.contexts, dc.0)?)
    }

    pub(super) fn raster_profile(&self, context: &Context) -> Result<RasterColors, Error> {
        let (planes, depth) = self.compatible_format(context)?;
        Ok(RasterColors::for_format(planes, depth))
    }

    pub(super) fn compatible_format(&self, context: &Context) -> Result<(u32, u32), Error> {
        if context.profile == DeviceProfile::Hercules {
            return Ok((1, 1));
        }
        if let Some(bitmap) = context.state.bitmap {
            let info = self.bitmap_info(bitmap)?;
            return Ok((info.planes, info.bits_per_pixel));
        }
        Ok((
            1,
            match context.output {
                ContextOutput::Memory { default_bits } => default_bits,
                _ => 32,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BitmapBits, Rop3};

    #[test]
    fn hercules_information_context_reports_oem_caps_and_compatible_pixels() {
        let mut pixels = [0; 4];
        let mut gdi = Gdi::new();
        let info = gdi.create_ic(DeviceProfile::Hercules).unwrap();
        for (item, value) in [
            (DeviceCap::WidthMm, 240),
            (DeviceCap::HeightMm, 140),
            (DeviceCap::Width, 720),
            (DeviceCap::Height, 348),
            (DeviceCap::BitsPixel, 1),
            (DeviceCap::Planes, 1),
            (DeviceCap::Colors, 2),
            (DeviceCap::LogicalDpiX, 96),
            (DeviceCap::LogicalDpiY, 72),
        ] {
            assert_eq!(gdi.get_device_caps(info, item as u32), Ok(value));
        }
        assert_eq!(gdi.get_device_caps(info, 54), Ok(-348));
        assert_eq!(gdi.get_device_caps(info, 103), Ok(0));
        assert_eq!(gdi.get_device_caps(info, 1), Ok(0x0101));
        assert_eq!(
            gdi.set_pixel(info, Point::default(), ColorRef::WHITE),
            Err(Error::InvalidParameter)
        );
        let light = ColorRef::rgb(255, 0, 127);
        let dark = ColorRef::rgb(255, 0, 126);
        assert_eq!(gdi.get_nearest_color(info, light), Ok(ColorRef::WHITE));
        assert_eq!(gdi.get_nearest_color(info, dark), Ok(ColorRef::BLACK));

        let memory = gdi.create_compatible_dc_from(info).unwrap();
        let bitmap = gdi
            .create_compatible_bitmap(memory, 4, 1, &mut pixels)
            .unwrap();
        gdi.select_bitmap(memory, bitmap).unwrap();
        gdi.set_pixel(memory, Point::new(0, 0), light).unwrap();
        gdi.set_pixel(memory, Point::new(1, 0), dark).unwrap();
        let mut bits = [0xff; 2];
        assert_eq!(gdi.bitmap_bits(bitmap, BitmapBits::Read(&mut bits)), Ok(2));
        assert_eq!(bits, [0x80, 0]);
        assert_eq!(
            gdi.create_dc(DeviceProfile::Hercules, bitmap),
            Err(Error::InUse)
        );
        gdi.select_default_bitmap(memory).unwrap();
        assert_eq!(
            gdi.create_dc(DeviceProfile::Hercules, bitmap),
            Err(Error::InvalidParameter)
        );
    }

    #[test]
    fn paints_realized_monochrome_before_rop_and_expands_mono_pixels_by_dc_colors() {
        let mut rgb = [0; 2];
        let mut mono = [0; 2];
        let mut gdi = Gdi::new();
        let src = gdi.create_compatible_dc().unwrap();
        let info = gdi.create_ic(DeviceProfile::Hercules).unwrap();
        let dst = gdi.create_compatible_dc_from(info).unwrap();
        let rgb = gdi.create_bitmap(2, 1, &mut rgb).unwrap();
        let mono = gdi.create_compatible_bitmap(dst, 2, 1, &mut mono).unwrap();
        gdi.select_bitmap(src, rgb).unwrap();
        gdi.select_bitmap(dst, mono).unwrap();
        let pink = ColorRef::rgb(255, 0, 128);
        gdi.set_background_color(src, pink).unwrap();
        gdi.set_pixel(dst, Point::new(0, 0), pink).unwrap();
        gdi.set_pixel(src, Point::new(0, 0), pink).unwrap();
        gdi.set_pixel(src, Point::new(1, 0), pink).unwrap();
        let rect = crate::Rect::new(0, 0, 2, 1);
        gdi.bit_blt(dst, rect, src, Point::default(), Rop3::SRCINVERT)
            .unwrap();
        assert_eq!(gdi.bitmap_pixels(mono).unwrap(), [0, ColorRef::WHITE.raw()]);

        let foreground = ColorRef::rgb(3, 4, 5);
        let background = ColorRef::rgb(6, 7, 8);
        gdi.set_text_color(src, foreground).unwrap();
        gdi.set_background_color(src, background).unwrap();
        gdi.bit_blt(src, rect, dst, Point::default(), Rop3::SRCCOPY)
            .unwrap();
        assert_eq!(
            gdi.bitmap_pixels(rgb).unwrap(),
            [foreground.raw(), background.raw()]
        );
    }

    #[test]
    fn device_initializer_receives_explicit_data_before_named_port_environment() {
        let mut storage = [0; 128];
        let mut gdi = Gdi::new();
        gdi.set_environment_storage(&mut storage).unwrap();
        gdi.set_environment(Some(b"LPT1:"), Some(b"Printer"), b"stored")
            .unwrap();
        let request = DeviceRequest {
            port: Some(b"lpt1"),
            device_name: Some(b"Printer"),
            ..DeviceRequest::new(DeviceProfile::MemoryRgb)
        };
        let dc = gdi
            .create_device_context(request, DeviceTarget::Information, |init| {
                assert_eq!(init, Some(b"stored".as_slice()));
                Ok(())
            })
            .unwrap();
        gdi.delete_dc(dc).unwrap();
        let request = DeviceRequest {
            initialization: Some(b"override"),
            ..request
        };
        let failure = gdi.create_device_context(request, DeviceTarget::Information, |init| {
            assert_eq!(init, Some(b"override".as_slice()));
            Err(Error::InvalidParameter)
        });
        assert_eq!(failure, Err(Error::InvalidParameter));
    }

    #[test]
    fn named_device_opens_with_information_display_and_compatible_modes() {
        let mut storage = [0; 64];
        let mut pixels = [0];
        let mut gdi = Gdi::new();
        gdi.set_environment_storage(&mut storage).unwrap();
        gdi.set_environment(Some(b"LPT1"), None, b"saved").unwrap();
        let request = DeviceRequest {
            port: Some(b"LPT1:"),
            device_name: Some(b"Hercules"),
            ..DeviceRequest::from_driver_name(b"display").unwrap()
        };
        assert_eq!(
            DeviceRequest::from_driver_name(b"CDMAGDA").unwrap().profile,
            DeviceProfile::Hercules
        );
        assert_eq!(
            DeviceRequest::from_driver_name(b"unknown"),
            Err(Error::InvalidParameter)
        );
        let info = gdi
            .open_device_context(request, DeviceTarget::Information, |activation| {
                assert_eq!(activation.mode, DeviceOpenMode::Information);
                assert_eq!(
                    activation.request,
                    DeviceRequest {
                        port: Some(b"LPT1"),
                        initialization: Some(b"saved"),
                        ..request
                    }
                );
                Ok::<_, ()>(())
            })
            .unwrap();
        for reference in [None, Some(info)] {
            let compatible = gdi
                .open_device_context(
                    request,
                    DeviceTarget::Compatible(reference),
                    |_| -> Result<(), ()> { panic!("compatible DC must not open the device") },
                )
                .unwrap();
            assert_eq!(
                gdi.get_device_caps(compatible, DeviceCap::Width as u32),
                Ok(720)
            );
            assert_eq!(
                gdi.get_device_caps(compatible, DeviceCap::BitsPixel as u32),
                Ok(1)
            );
        }

        let bitmap = gdi.create_bitmap(1, 1, &mut pixels).unwrap();
        let request = DeviceRequest {
            profile: DeviceProfile::MemoryRgb,
            initialization: Some(b"explicit"),
            ..request
        };
        assert_eq!(
            gdi.open_device_context(request, DeviceTarget::Bitmap(bitmap), |activation| {
                assert_eq!(activation.mode, DeviceOpenMode::Display);
                assert_eq!(
                    activation.request.initialization,
                    Some(b"explicit".as_slice())
                );
                Err(17)
            }),
            Err(DeviceLifecycleError::Driver(17))
        );
        gdi.create_dc(DeviceProfile::MemoryRgb, bitmap).unwrap();
    }

    #[test]
    fn context_handles_are_reserved_before_driver_activation() {
        let mut gdi = Gdi::new();
        gdi.next_handle = super::super::STOCK_FONT_BASE - 1;
        let result = gdi.open_device_context(
            DeviceRequest::new(DeviceProfile::Hercules),
            DeviceTarget::Information,
            |_| -> Result<(), ()> { panic!("driver activated without a free pair of handles") },
        );
        assert_eq!(result, Err(DeviceLifecycleError::Context(Error::Capacity)));
    }

    #[test]
    fn compatible_bitmap_inherits_selected_depth_and_default_memory_is_monochrome() {
        let mut gdi = Gdi::new();
        let mut original = [0; 1];
        let mut derived = [0; 1];
        let mut blank = [0; 1];
        let dc = gdi.create_compatible_dc().unwrap();
        let creates = gdi.create_compatible_dc_from(dc).unwrap();
        let default = gdi
            .create_compatible_bitmap(creates, 1, 1, &mut blank)
            .unwrap();
        assert_eq!(gdi.bitmap_info(default).unwrap().bits_per_pixel, 1);
        let rgb = gdi
            .add_bitmap(crate::BitmapInfo::new(1, 1, 24).unwrap(), &mut original)
            .unwrap();
        gdi.select_bitmap(dc, rgb).unwrap();
        let copy = gdi
            .create_compatible_bitmap(dc, 1, 1, &mut derived)
            .unwrap();
        assert_eq!(gdi.bitmap_info(copy).unwrap().bits_per_pixel, 24);
    }
}
