use super::{FontMetrics, LogFont};
use crate::{DcHandle, Error, Gdi, Mapping, Point};

/// One entry emitted by a device driver's font enumerator. At the driver
/// boundary the lengths are in device pixels. The application callback
/// receives this record in logical units with the device-font flags set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceFont {
    pub logical: LogFont,
    pub metrics: FontMetrics,
    pub descent: u32,
    pub overhang: u32,
    pub font_type: u32,
}

impl DeviceFont {
    pub const RASTER_FONTTYPE: u32 = 1;
    pub const DEVICE_FONTTYPE: u32 = 2;

    fn to_logical(mut self, mapping: Mapping) -> Result<Self, Error> {
        let origin = mapping.device_to_logical(Point::default())?;
        let horizontal = |value: i32| {
            let point = mapping.device_to_logical(Point::new(value, 0))?;
            Ok::<u32, Error>(point.x.abs_diff(origin.x))
        };
        let vertical = |value: i32| {
            let point = mapping.device_to_logical(Point::new(0, value))?;
            Ok::<u32, Error>(point.y.abs_diff(origin.y))
        };
        let coordinate = |value: u32| i32::try_from(value).map_err(|_| Error::Overflow);

        self.logical.height = coordinate(vertical(self.logical.height)?)?;
        self.logical.width = coordinate(horizontal(self.logical.width)?)?;
        self.metrics.height = vertical(coordinate(self.metrics.height)?)?;
        self.metrics.ascent = vertical(coordinate(self.metrics.ascent)?)?;
        self.descent = vertical(coordinate(self.descent)?)?;
        self.metrics.internal_leading = vertical(coordinate(self.metrics.internal_leading)?)?;
        self.metrics.external_leading = vertical(coordinate(self.metrics.external_leading)?)?;
        self.metrics.average_width = horizontal(coordinate(self.metrics.average_width)?)?;
        self.metrics.max_width = horizontal(coordinate(self.metrics.max_width)?)?;
        self.overhang = horizontal(coordinate(self.overhang)?)?;

        let vector_pitch = u32::from(self.font_type & Self::RASTER_FONTTYPE == 0) << 1;
        self.font_type |= Self::DEVICE_FONTTYPE;
        self.metrics.pitch_and_family =
            (self.metrics.pitch_and_family & !0x0e) | vector_pitch | 0x08;
        Ok(self)
    }
}

impl Gdi<'_> {
    /// Convert one device font and forward the application callback's result.
    pub fn enum_callback(
        &self,
        dc: DcHandle,
        font: DeviceFont,
        callback: impl FnMut(DeviceFont) -> i32,
    ) -> Result<i32, Error> {
        self.enum_device_fonts(dc, core::iter::once(font), callback)
    }

    /// Forward records supplied by the device driver's font enumerator in
    /// driver order. A zero callback result ends enumeration immediately.
    pub fn enum_device_fonts(
        &self,
        dc: DcHandle,
        fonts: impl IntoIterator<Item = DeviceFont>,
        mut callback: impl FnMut(DeviceFont) -> i32,
    ) -> Result<i32, Error> {
        let mapping = self.mapping(dc)?;
        let mut result = 0;
        for font in fonts {
            result = callback(font.to_logical(mapping)?);
            if result == 0 {
                break;
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn driver_font(font_type: u32) -> DeviceFont {
        DeviceFont {
            logical: LogFont {
                height: 60_000,
                width: 37_000,
                orientation: 1800,
                ..LogFont::default()
            }
            .with_face(b"Plotter")
            .unwrap(),
            metrics: FontMetrics {
                point_size: 20,
                vertical_dpi: 300,
                horizontal_dpi: 600,
                ascent: 16,
                internal_leading: 3,
                external_leading: 2,
                italic: false,
                underlined: true,
                strike_out: false,
                weight: 400,
                charset: 0,
                height: 20,
                pitch_and_family: 0x27,
                average_width: 8,
                max_width: 10,
                first_char: 32,
                last_char: 127,
                default_char: 32,
                break_char: 32,
            },
            descent: 4,
            overhang: 2,
            font_type,
        }
    }

    #[test]
    fn driver_enum_callback_converts_both_descriptors_and_returns_caller_result() {
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let mapping = Mapping::new(
            Point::new(40, 70),
            Point::new(4, -6),
            Point::new(12, 25),
            Point::new(2, 2),
        )
        .unwrap();
        gdi.set_mapping(dc, mapping).unwrap();
        let extent = gdi.enum_callback(dc, driver_font(0x10), |font| {
            assert_eq!(font.logical.height, 180_000);
            assert_eq!(font.logical.width, 74_000);
            assert_eq!(font.logical.face_name(), b"Plotter");
            assert_eq!(font.logical.orientation, 1800);
            assert_eq!(font.metrics.height, 60);
            assert_eq!(font.metrics.ascent, 48);
            assert_eq!(font.descent, 12);
            assert_eq!(font.metrics.internal_leading, 9);
            assert_eq!(font.metrics.external_leading, 6);
            assert_eq!(font.metrics.average_width, 16);
            assert_eq!(font.metrics.max_width, 20);
            assert_eq!(font.overhang, 4);
            assert_eq!(font.metrics.horizontal_dpi, 600);
            assert_eq!(font.metrics.vertical_dpi, 300);
            assert_eq!(font.metrics.pitch_and_family, 0x2b);
            assert_eq!(font.font_type, 0x12);
            -29
        });
        assert_eq!(extent, Ok(-29));
    }

    #[test]
    fn driver_enum_stops_on_zero_and_never_dispatches_unrepresentable_metrics() {
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let mut requests = 0;
        let fonts = core::iter::from_fn(|| {
            requests += 1;
            Some(driver_font(DeviceFont::RASTER_FONTTYPE))
        });
        let result = gdi.enum_device_fonts(dc, fonts, |font| {
            assert_eq!(font.metrics.pitch_and_family, 0x29);
            assert_eq!(font.font_type, 3);
            0
        });
        assert_eq!(result, Ok(0));
        assert_eq!(requests, 1);

        let mut bad = driver_font(0);
        bad.metrics.height = u32::MAX;
        assert_eq!(
            gdi.enum_callback(dc, bad, |_| panic!()),
            Err(Error::Overflow)
        );
    }
}
