use crate::Error;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    pub(crate) fn offset(self, delta: Self) -> Result<Self, Error> {
        Ok(Self::new(
            self.x.checked_add(delta.x).ok_or(Error::Overflow)?,
            self.y.checked_add(delta.y).ok_or(Error::Overflow)?,
        ))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    pub const fn contains(self, point: Point) -> bool {
        self.left <= point.x && point.x < self.right && self.top <= point.y && point.y < self.bottom
    }

    pub fn intersection(self, other: Self) -> Self {
        Self::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        )
    }

    pub(crate) fn bounds(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self::new(
            self.left.min(other.left),
            self.top.min(other.top),
            self.right.max(other.right),
            self.bottom.max(other.bottom),
        )
    }

    pub fn area(self) -> u64 {
        if self.is_empty() {
            return 0;
        }
        u64::from(self.left.abs_diff(self.right)) * u64::from(self.top.abs_diff(self.bottom))
    }

    pub(crate) fn offset(self, delta: Point) -> Result<Self, Error> {
        let add = |coordinate: i32, delta| coordinate.checked_add(delta).ok_or(Error::Overflow);
        Ok(Self::new(
            add(self.left, delta.x)?,
            add(self.top, delta.y)?,
            add(self.right, delta.x)?,
            add(self.bottom, delta.y)?,
        ))
    }

    pub(crate) fn normalized(self) -> Self {
        Self::new(
            self.left.min(self.right),
            self.top.min(self.bottom),
            self.left.max(self.right),
            self.top.max(self.bottom),
        )
    }
}

/// Mapping mode numbers from the Win16 SDK.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MapMode {
    Text = 1,
    LoMetric = 2,
    HiMetric = 3,
    LoEnglish = 4,
    HiEnglish = 5,
    Twips = 6,
    Isotropic = 7,
    Anisotropic = 8,
}

impl MapMode {
    /// Decode a Windows mapping mode number.
    pub const fn from_code(code: u32) -> Result<Self, Error> {
        Ok(match code {
            1 => Self::Text,
            2 => Self::LoMetric,
            3 => Self::HiMetric,
            4 => Self::LoEnglish,
            5 => Self::HiEnglish,
            6 => Self::Twips,
            7 => Self::Isotropic,
            8 => Self::Anisotropic,
            _ => return Err(Error::InvalidParameter),
        })
    }

    pub(crate) const fn custom_extents(self) -> bool {
        matches!(self, Self::Isotropic | Self::Anisotropic)
    }

    fn unit_mm(self) -> Option<(u64, u64)> {
        // Logical unit as a rational number of millimeters. One inch is
        // exactly 127/5 mm and one printer's point is 1/72 inch.
        Some(match self {
            Self::LoMetric => (1, 10),
            Self::HiMetric => (1, 100),
            Self::LoEnglish => (127, 500),
            Self::HiEnglish => (127, 5_000),
            Self::Twips => (127, 7_200),
            _ => return None,
        })
    }
}

/// The raster's pixel resolution and physical size reported by its driver.
/// Memory contexts can omit this when working in device pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeviceMetrics {
    pixels: Point,
    millimeters: Point,
}

impl DeviceMetrics {
    pub fn new(pixels: Point, millimeters: Point) -> Result<Self, Error> {
        if pixels.x <= 0 || pixels.y <= 0 || millimeters.x <= 0 || millimeters.y <= 0 {
            return Err(Error::InvalidParameter);
        }
        Ok(Self {
            pixels,
            millimeters,
        })
    }

    pub const fn pixels(self) -> Point {
        self.pixels
    }
    pub const fn millimeters(self) -> Point {
        self.millimeters
    }
}

/// Logical-to-device mapping. Extents can be negative to reverse an axis.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mapping {
    window_origin: Point,
    window_extent: Point,
    viewport_origin: Point,
    viewport_extent: Point,
    device_origin: Point,
}

impl Mapping {
    pub const TEXT: Self = Self {
        window_origin: Point::new(0, 0),
        window_extent: Point::new(1, 1),
        viewport_origin: Point::new(0, 0),
        viewport_extent: Point::new(1, 1),
        device_origin: Point::new(0, 0),
    };

    pub fn new(
        window_origin: Point,
        window_extent: Point,
        viewport_origin: Point,
        viewport_extent: Point,
    ) -> Result<Self, Error> {
        if window_extent.x == 0
            || window_extent.y == 0
            || viewport_extent.x == 0
            || viewport_extent.y == 0
        {
            return Err(Error::InvalidParameter);
        }
        Ok(Self {
            window_origin,
            window_extent,
            viewport_origin,
            viewport_extent,
            device_origin: Point::default(),
        })
    }

    pub const fn window_origin(self) -> Point {
        self.window_origin
    }
    pub const fn window_extent(self) -> Point {
        self.window_extent
    }
    pub const fn viewport_origin(self) -> Point {
        self.viewport_origin
    }
    pub const fn viewport_extent(self) -> Point {
        self.viewport_extent
    }

    pub(crate) fn with_window_origin(self, window_origin: Point) -> Self {
        Self {
            window_origin,
            ..self
        }
    }

    pub(crate) fn with_viewport_origin(self, viewport_origin: Point) -> Self {
        Self {
            viewport_origin,
            ..self
        }
    }

    pub(crate) fn with_device_origin(self, device_origin: Point) -> Self {
        Self {
            device_origin,
            ..self
        }
    }

    pub(crate) fn with_mode(
        self,
        mode: MapMode,
        metrics: Option<DeviceMetrics>,
    ) -> Result<Self, Error> {
        match mode {
            MapMode::Text => {
                self.with_extents(Self::TEXT.window_extent, Self::TEXT.viewport_extent)
            }
            MapMode::Anisotropic => Ok(self),
            MapMode::Isotropic if metrics.is_none() => {
                self.with_extents(Point::new(1, 1), Point::new(1, -1))
            }
            _ => {
                let metrics = metrics.ok_or(Error::InvalidParameter)?;
                let (multiplier, divisor) = if mode == MapMode::Isotropic {
                    MapMode::LoMetric.unit_mm().unwrap()
                } else {
                    mode.unit_mm().ok_or(Error::InvalidParameter)?
                };
                let (wx, vx) =
                    reduced_extent(metrics.millimeters.x, metrics.pixels.x, multiplier, divisor)?;
                let (wy, vy) =
                    reduced_extent(metrics.millimeters.y, metrics.pixels.y, multiplier, divisor)?;
                self.with_extents(Point::new(wx, wy), Point::new(vx, -vy))
            }
        }
    }

    pub(crate) fn with_extents(self, window: Point, viewport: Point) -> Result<Self, Error> {
        Self::new(self.window_origin, window, self.viewport_origin, viewport)
    }

    /// Reduce the larger physical scale, keeping both axis signs. If a
    /// fractional device pixel is needed, choose the nearest representable
    /// nonzero viewport extent.
    pub(crate) fn isotropic(self, metrics: Option<DeviceMetrics>) -> Self {
        let pixels = metrics.map_or(Point::new(1, 1), DeviceMetrics::pixels);
        let mm = metrics.map_or(Point::new(1, 1), DeviceMetrics::millimeters);
        let viewport_x = self.viewport_extent.x.unsigned_abs();
        let viewport_y = self.viewport_extent.y.unsigned_abs();
        // Four positive i32-width factors may not fit in u64.
        let scale_x_divisor =
            (mm.x as u128) * u128::from(self.window_extent.y.unsigned_abs()) * (pixels.y as u128);
        let scale_y_divisor =
            (mm.y as u128) * u128::from(self.window_extent.x.unsigned_abs()) * (pixels.x as u128);
        let x = u128::from(viewport_x) * scale_x_divisor;
        let y = u128::from(viewport_y) * scale_y_divisor;
        let mut adjusted = self;
        if x > y {
            adjusted.viewport_extent.x = with_magnitude(
                self.viewport_extent.x,
                nearest_extent(y, scale_x_divisor, viewport_x),
            );
        } else if y > x {
            adjusted.viewport_extent.y = with_magnitude(
                self.viewport_extent.y,
                nearest_extent(x, scale_y_divisor, viewport_y),
            );
        }
        adjusted
    }

    pub fn logical_to_device(self, point: Point) -> Result<Point, Error> {
        self.convert(point, false)
    }

    pub fn device_to_logical(self, point: Point) -> Result<Point, Error> {
        self.convert(point, true)
    }

    pub(crate) fn map_rect(self, rect: Rect) -> Result<Rect, Error> {
        let start = self.logical_to_device(Point::new(rect.left, rect.top))?;
        let end = self.logical_to_device(Point::new(rect.right, rect.bottom))?;
        Ok(Rect::new(start.x, start.y, end.x, end.y))
    }

    pub(crate) fn map_subpixel(self, point: [i64; 2], unit: i64) -> Result<[i64; 2], Error> {
        let transform = |coordinate: i64, window: i32, ws: i32, viewport: i32, vs: i32, dc: i32| {
            let delta = i128::from(coordinate) - i128::from(window) * i128::from(unit);
            let origin = (i64::from(viewport) + i64::from(dc)) * unit;
            let result = delta * i128::from(vs) / i128::from(ws) + i128::from(origin);
            let result = i64::try_from(result).map_err(|_| Error::Overflow)?;
            if result < i64::from(i32::MIN) * unit || result > i64::from(i32::MAX) * unit {
                return Err(Error::Overflow);
            }
            Ok(result)
        };
        Ok([
            transform(
                point[0],
                self.window_origin.x,
                self.window_extent.x,
                self.viewport_origin.x,
                self.viewport_extent.x,
                self.device_origin.x,
            )?,
            transform(
                point[1],
                self.window_origin.y,
                self.window_extent.y,
                self.viewport_origin.y,
                self.viewport_extent.y,
                self.device_origin.y,
            )?,
        ])
    }

    pub(crate) fn unmap_rect(self, rect: Rect) -> Result<Rect, Error> {
        let start = self.device_to_logical(Point::new(rect.left, rect.top))?;
        let end = self.device_to_logical(Point::new(rect.right, rect.bottom))?;
        Ok(Rect::new(start.x, start.y, end.x, end.y).normalized())
    }

    pub(crate) fn map_delta(self, delta: Point) -> Result<Point, Error> {
        Self {
            window_origin: Point::default(),
            viewport_origin: Point::default(),
            device_origin: Point::default(),
            ..self
        }
        .convert(delta, false)
    }

    fn convert(self, point: Point, inverse: bool) -> Result<Point, Error> {
        let transform =
            |coordinate: i32, window: i32, ws: i32, viewport: i32, vs: i32, origin: i32| {
                let window = i64::from(window);
                let viewport = i64::from(viewport) + i64::from(origin);
                let (from, divisor, to, scale) = if inverse {
                    (viewport, vs, window, ws)
                } else {
                    (window, ws, viewport, vs)
                };
                let delta = i64::from(coordinate) - from;
                // With the extra DC origin, the product may use all 64 unsigned bits.
                let magnitude = delta.unsigned_abs() * u64::from(scale.unsigned_abs());
                let divisor_magnitude = u64::from(divisor.unsigned_abs());
                let rounded = magnitude / divisor_magnitude
                    + u64::from(2 * (magnitude % divisor_magnitude) >= divisor_magnitude);
                let signed = i64::try_from(rounded).map_err(|_| Error::Overflow)?;
                let signed = if (delta < 0) ^ (scale < 0) ^ (divisor < 0) {
                    -signed
                } else {
                    signed
                };
                let result = signed.checked_add(to).ok_or(Error::Overflow)?;
                i32::try_from(result).map_err(|_| Error::Overflow)
            };
        Ok(Point::new(
            transform(
                point.x,
                self.window_origin.x,
                self.window_extent.x,
                self.viewport_origin.x,
                self.viewport_extent.x,
                self.device_origin.x,
            )?,
            transform(
                point.y,
                self.window_origin.y,
                self.window_extent.y,
                self.viewport_origin.y,
                self.viewport_extent.y,
                self.device_origin.y,
            )?,
        ))
    }
}

fn reduced_extent(
    millimeters: i32,
    pixels: i32,
    multiplier: u64,
    divisor: u64,
) -> Result<(i32, i32), Error> {
    let numerator = pixels as u64 * multiplier;
    let denominator = millimeters as u64 * divisor;
    let (mut a, mut b) = (numerator, denominator);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let window = i32::try_from(denominator / a).map_err(|_| Error::Overflow)?;
    let viewport = i32::try_from(numerator / a).map_err(|_| Error::Overflow)?;
    Ok((window, viewport))
}

fn nearest_extent(numerator: u128, denominator: u128, bound: u32) -> u32 {
    // A binary search keeps the rational arithmetic exact without depending on
    // a target runtime for u128 division.
    let (mut lower, mut upper) = (0, bound);
    while lower < upper {
        let candidate = lower + (upper - lower).div_ceil(2);
        if u128::from(candidate) * denominator <= numerator {
            lower = candidate;
        } else {
            upper = candidate - 1;
        }
    }
    let remainder = numerator - u128::from(lower) * denominator;
    if remainder * 2 >= denominator && lower < bound {
        lower + 1
    } else {
        lower.max(1)
    }
}

fn with_magnitude(original: i32, magnitude: u32) -> i32 {
    if original < 0 {
        -(i64::from(magnitude)) as i32
    } else {
        magnitude as i32
    }
}

fn round_ratio(numerator: i64, denominator: i64) -> i64 {
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    if remainder.abs() * 2 >= denominator.abs() {
        quotient
            + if (numerator < 0) == (denominator < 0) {
                1
            } else {
                -1
            }
    } else {
        quotient
    }
}

/// Multiply and divide with round-to-nearest, widening intermediates to i64.
pub fn mul_div(number: i32, numerator: i32, denominator: i32) -> Result<i32, Error> {
    if denominator == 0 {
        return Err(Error::InvalidParameter);
    }
    let product = i64::from(number) * i64::from(numerator);
    i32::try_from(round_ratio(product, i64::from(denominator))).map_err(|_| Error::Overflow)
}

/// Visit the logical points of the line, excluding its final endpoint.
pub fn line_dda(from: Point, to: Point, mut visit: impl FnMut(Point)) {
    let dx = i64::from(to.x) - i64::from(from.x);
    let dy = i64::from(to.y) - i64::from(from.y);
    let step_x = dx.signum() as i32;
    let step_y = dy.signum() as i32;
    let (major_step, minor_step, major, minor) = if dx.abs() > dy.abs() {
        (
            Point::new(step_x, 0),
            Point::new(0, step_y),
            dx.abs(),
            dy.abs(),
        )
    } else {
        (
            Point::new(0, step_y),
            Point::new(step_x, 0),
            dy.abs(),
            dx.abs(),
        )
    };
    // The OEM midpoint convention depends on the direction along the y axis.
    let mut phase = if dy < 0 { (major - 1) / 2 } else { major / 2 };
    let mut point = from;
    for _ in 0..major {
        visit(point);
        point.x += major_step.x;
        point.y += major_step.y;
        phase -= minor;
        if phase < 0 {
            point.x += minor_step.x;
            point.y += minor_step.y;
            phase += major;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawing_origin_can_cancel_a_wide_viewport_translation() {
        let mapping = Mapping::TEXT
            .with_viewport_origin(Point::new(i32::MAX, i32::MIN))
            .with_device_origin(Point::new(i32::MAX, i32::MIN));
        let logical = Point::new(i32::MIN, i32::MAX);
        let device = Point::new(i32::MAX - 1, i32::MIN + 1);
        // The y shift is exactly -2^32, so this point is one below MIN.
        assert_eq!(mapping.logical_to_device(logical), Err(Error::Overflow));
        let mapping = mapping.with_device_origin(Point::new(i32::MAX, i32::MIN + 2));
        assert_eq!(mapping.logical_to_device(logical), Ok(device));
        assert_eq!(mapping.device_to_logical(device), Ok(logical));
    }

    #[test]
    fn line_dda_uses_oem_midpoint_ties_excludes_end_and_accepts_wide_coordinates() {
        let (a, b) = (
            Point::new(i32::MAX - 4, i32::MIN),
            Point::new(i32::MAX, i32::MIN + 2),
        );
        let mut output = [Point::default(); 4];
        let mut next = 0;
        line_dda(a, b, |point| {
            output[next] = point;
            next += 1;
        });
        assert_eq!(next, 4);
        assert_eq!(
            output,
            [
                a,
                Point::new(i32::MAX - 3, i32::MIN),
                Point::new(i32::MAX - 2, i32::MIN + 1),
                Point::new(i32::MAX - 1, i32::MIN + 1)
            ]
        );
        next = 0;
        line_dda(b, a, |point| {
            output[next] = point;
            next += 1;
        });
        assert_eq!(next, 4);
        assert_eq!(
            output,
            [
                b,
                Point::new(i32::MAX - 1, i32::MIN + 1),
                Point::new(i32::MAX - 2, i32::MIN + 1),
                Point::new(i32::MAX - 3, i32::MIN)
            ]
        );
        line_dda(a, a, |_| panic!("a zero-length line contains no points"));
    }
}
