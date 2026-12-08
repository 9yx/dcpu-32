//! ARCPARAMS maps a unit circle into world space before the PS transforms.
use crate::{
    coverage::Coverage,
    path::{FillMode, Path},
    transform::MatrixLf, BoxStyle, Gpi, GpiError, GpiResult, Point, Rect,
};

mod outline;

const ONE: i32 = 1 << 16;
const QUARTER_ELLIPSE_WEIGHT: i32 = 46_341; // 1 / sqrt(2) in 16.16
pub(crate) const QUARTER: i32 = 90 * ONE;
pub(crate) const TURN: i32 = 4 * QUARTER;
const UNIT: i64 = 1 << 30;

#[derive(Clone, Copy)]
enum CurveEndpoint {
    Excluded,
    Included,
    Shared,
}

pub(crate) fn fillet_midpoint(a: Point, b: Point) -> Point {
    let mid = |a: i32, b: i32| ((i64::from(a) + i64::from(b)) / 2) as i32;
    Point::new(mid(a.x, b.x), mid(a.y, b.y))
}

fn fillet_point([start, control, end]: [Point; 3], sharpness: i32, t: i32) -> Point {
    let u = i128::from(ONE - t);
    let t = i128::from(t);
    let weights = [
        u * u * i128::from(ONE),
        2 * u * t * i128::from(sharpness),
        t * t * i128::from(ONE),
    ];
    let total = weights.iter().sum::<i128>();
    let axis = |a: i32, b: i32, c: i32| {
        let value = weights[0] * i128::from(a)
            + weights[1] * i128::from(b)
            + weights[2] * i128::from(c);
        ((value + value.signum() * (total / 2)) / total) as i32
    };
    Point::new(axis(start.x, control.x, end.x), axis(start.y, control.y, end.y))
}

pub(crate) fn validate_sharp_fillets(points: &[Point], sharpness: &[i32]) -> GpiResult<()> {
    if points.is_empty()
        || points.len() % 2 != 0
        || points.len() / 2 != sharpness.len()
        || sharpness.iter().any(|w| *w < 0)
    {
        return Err(GpiError::INVALID_PARAMETER);
    }
    Ok(())
}

pub(crate) fn validate_partial_arc(scale: i32, start: i32, sweep: i32) -> GpiResult<()> {
    validate_arc_scale(scale)?;
    if start < 0 || sweep < 0 {
        return Err(GpiError::INVALID_PARAMETER);
    }
    Ok(())
}

pub(crate) fn validate_arc_scale(scale: i32) -> GpiResult<()> {
    if !(ONE..=255 * ONE).contains(&scale) {
        return Err(GpiError::INVALID_PARAMETER);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(C)]
pub struct ArcParams {
    pub p: i32,
    pub q: i32,
    pub r: i32,
    pub s: i32,
}

impl ArcParams {
    pub const CIRCLE: Self = Self {
        p: 1,
        q: 1,
        r: 0,
        s: 0,
    };

    pub fn is_degenerate(self) -> bool {
        self.determinant() == 0
    }

    fn determinant(self) -> i128 {
        i128::from(self.p) * i128::from(self.q) - i128::from(self.r) * i128::from(self.s)
    }

    fn model_bounds(
        self, center: Point, scale: i32, model: MatrixLf, start: i32, sweep: i32,
    ) -> GpiResult<Rect> {
        // Each model axis has the form k + a*cos(t) + b*sin(t).
        // Keep k, a and b in 32.32 until rounding the two extrema outward.
        const UNIT: i128 = 1 << 32;
        let full = sweep >= TURN;
        let mut bounds = crate::EMPTY_BOUNDARY;
        let angles = [start, (start + sweep % TURN) % TURN];
        if !full {
            for angle in angles {
                let p = model.convert(self.point(center, scale, angle)?)?;
                bounds.left = bounds.left.min(p.x);
                bounds.right = bounds.right.max(p.x);
                bounds.bottom = bounds.bottom.min(p.y);
                bounds.top = bounds.top.max(p.y);
            }
        }
        let directions = (!full).then(|| angles.map(circle));
        let axis = |column: usize, low: i32, high: i32| -> GpiResult<(i32, i32)> {
            let x = i128::from(model.0[column]);
            let y = i128::from(model.0[column + 3]);
            let k = (x * i128::from(center.x) + y * i128::from(center.y)) * i128::from(ONE)
                + i128::from(model.0[column + 6]) * UNIT;
            let coefficient = |u, v| {
                (x * i128::from(u) + y * i128::from(v)) * i128::from(scale)
            };
            let a = coefficient(self.p, self.s);
            let b = coefficient(self.r, self.q);
            // An axis reaches its maximum in the direction (a, b).
            // Use the two endpoint half-planes to test that direction.
            let includes = |a: i128, b: i128| {
                let Some([(start_x, start_y), (end_x, end_y)]) = directions else {
                    return true;
                };
                let after_start = i128::from(start_x) * b >= i128::from(start_y) * a;
                let before_end = a * i128::from(end_y) >= b * i128::from(end_x);
                if sweep <= 2 * QUARTER {
                    after_start && before_end
                } else {
                    after_start || before_end
                }
            };
            let has_minimum = includes(-a, -b);
            let has_maximum = includes(a, b);
            if !has_minimum && !has_maximum {
                return Ok((low, high));
            }
            let (a, b) = (a.unsigned_abs(), b.unsigned_abs());
            let squared = a.checked_mul(a)
                .and_then(|aa| b.checked_mul(b)?.checked_add(aa))
                .ok_or(GpiError::INVALID_PARAMETER)?;
            let root = squared.isqrt();
            let radius = (root + u128::from(root * root != squared)) as i128;
            let (mut low, mut high) = (i128::from(low), i128::from(high));
            if has_minimum {
                low = low.min((k - radius).div_euclid(UNIT));
            }
            if has_maximum {
                high = high.max(-(-k - radius).div_euclid(UNIT));
            }
            Ok((
                i32::try_from(low).map_err(|_| GpiError::INVALID_PARAMETER)?,
                i32::try_from(high).map_err(|_| GpiError::INVALID_PARAMETER)?,
            ))
        };
        let (left, right) = axis(0, bounds.left, bounds.right)?;
        let (bottom, top) = axis(1, bounds.bottom, bounds.top)?;
        Ok(Rect::new(left, bottom, right, top))
    }

    pub(crate) fn point(self, center: Point, scale: i32, angle: i32) -> GpiResult<Point> {
        let (cos, sin) = circle(angle);
        let coordinate = |origin: i32, a: i32, b: i32| {
            let value = i64::from(a) * cos + i64::from(b) * sin;
            let scaled = (i128::from(value) * i128::from(scale) + (1i128 << 45)) >> 46;
            i32::try_from(i128::from(origin) + scaled).map_err(|_| GpiError::INVALID_PARAMETER)
        };
        Ok(Point::new(
            coordinate(center.x, self.p, self.r)?,
            coordinate(center.y, self.s, self.q)?,
        ))
    }
}

// CORDIC angles in 16.16 degrees, vector components in Q30.
const ANGLES: [i32; 23] = [
    2949120, 1740967, 919879, 466945, 234379, 117304, 58666, 29335, 14668, 7334, 3667, 1833,
    917, 458, 229, 115, 57, 29, 14, 7, 4, 2, 1,
];

fn circle(angle: i32) -> (i64, i64) {
    let mut z = angle % QUARTER;
    let (mut x, mut y) = (UNIT, 0);
    if z != 0 {
        x = 652032874; // reciprocal CORDIC gain
        for (i, step) in ANGLES.into_iter().enumerate() {
            if z >= 0 {
                (x, y, z) = (x - (y >> i), y + (x >> i), z - step);
            } else {
                (x, y, z) = (x + (y >> i), y - (x >> i), z + step);
            }
        }
    }
    match (angle / QUARTER) % 4 {
        0 => (x, y),
        1 => (-y, x),
        2 => (-x, -y),
        _ => (y, -x),
    }
}

// Sample each quarter ellipse at 16 intervals, keeping a complete outline
// within the presentation space's path capacity.
const BOX_ARC_STEPS: usize = 16;
const BOX_ARC_POINTS: usize = BOX_ARC_STEPS + 1;

pub(super) fn rounded_box_outline(first: Point, diagonal: Point, axes: Point) -> [Point; 4 * BOX_ARC_POINTS] {
    let left = i64::from(first.x.min(diagonal.x));
    let right = i64::from(first.x.max(diagonal.x));
    let bottom = i64::from(first.y.min(diagonal.y));
    let top = i64::from(first.y.max(diagonal.y));
    let width = i64::from(axes.x).min(right - left);
    let height = i64::from(axes.y).min(top - bottom);
    // Double the center coordinates so odd axis lengths retain half-unit radii.
    let centers = [
        (2 * right - width, 2 * top - height),
        (2 * left + width, 2 * top - height),
        (2 * left + width, 2 * bottom + height),
        (2 * right - width, 2 * bottom + height),
    ];
    let heading_right = diagonal.x >= first.x;
    let heading_up = diagonal.y >= first.y;
    let start = match (heading_right, heading_up) {
        (true, true) => 2,
        (false, true) => 3,
        (false, false) => 0,
        (true, false) => 1,
    };
    let clockwise = heading_right != heading_up;
    core::array::from_fn(|i| {
        let corner = i / BOX_ARC_POINTS;
        let quarter = (start + if clockwise { 4 - corner } else { corner }) % 4;
        let step = i % BOX_ARC_POINTS;
        let step = if clockwise { BOX_ARC_STEPS - step } else { step };
        let angle = quarter as i32 * QUARTER + step as i32 * (QUARTER / BOX_ARC_STEPS as i32);
        let (cos, sin) = circle(angle);
        let (x, y) = centers[quarter];
        let coordinate = |center, axis, component| ((center * UNIT + axis * component + UNIT) >> 31) as i32;
        Point::new(coordinate(x, width, cos), coordinate(y, height, sin))
    })
}

fn radial_angle(x: f64, y: f64) -> i32 {
    if x == 0.0 {
        return if y < 0.0 { 3 * QUARTER } else { QUARTER };
    }
    if y == 0.0 {
        return if x < 0.0 { 2 * QUARTER } else { 0 };
    }
    let scale = UNIT as f64 / x.abs().max(y.abs());
    let (mut x, mut y) = ((x * scale) as i64, (y * scale) as i64);
    let mut angle = 0;
    if x < 0 {
        (x, y) = (-x, -y);
        angle = 2 * QUARTER;
    }
    for (i, step) in ANGLES.into_iter().enumerate() {
        if y > 0 {
            (x, y, angle) = (x + (y >> i), y - (x >> i), angle + step);
        } else if y < 0 {
            (x, y, angle) = (x - (y >> i), y + (x >> i), angle - step);
        }
    }
    angle.rem_euclid(TURN)
}

// ceil(sqrt(4*d^3)). For full-range LONG coordinates the radicand needs
// more than 128 bits. Consume pairs of bits of d^3, then one zero pair,
// using the integer square-root algorithm in base four.
fn cubic_radical(d: u64) -> i128 {
    let d = u128::from(d);
    let square = d * d;
    if let Some(n) = square.checked_mul(d * 4) {
        let root = n.isqrt();
        return (root + u128::from(root * root != n)) as i128;
    }

    let low = (square as u64 as u128) * d;
    let high = (square >> 64) * d + (low >> 64);
    let words = [(high >> 64) as u64, high as u64, low as u64];
    let mut root = 0u128;
    let mut remainder = 0u128;
    let mut digit = |pair| {
        remainder = (remainder << 2) | pair;
        let trial = (root << 2) + 1;
        root <<= 1;
        if remainder >= trial {
            remainder -= trial;
            root += 1;
        }
    };
    for word in words {
        for shift in (0..64).step_by(2).rev() {
            digit(u128::from(word >> shift & 3));
        }
    }
    digit(0);
    (root + u128::from(remainder != 0)) as i128
}

fn cubic_axis_bounds(coords: [i32; 4]) -> (i32, i32) {
    let [p, q, r, s] = coords.map(i128::from);
    let mut low = p.min(s);
    let mut high = p.max(s);
    if (low..=high).contains(&q) && (low..=high).contains(&r) {
        return (low as i32, high as i32);
    }

    // Derivative / 3 = a * t^2 + 2 * b * t + c for t in (0,1).
    let c = q - p;
    let b = (r - q) - c;
    let a = (s - r) - (r - q) - b;
    let interior = |num: i128, den: i128| {
        num != 0 && num.signum() == den.signum() && num.abs() < den.abs()
    };
    if a == 0 {
        if interior(-c, 2 * b) {
            // At the extremum of the quadratic, y = p - 3 * c^2/(4 * b).
            let delta = (3 * c * c + 4 * b.abs() - 1) / (4 * b.abs());
            low = low.min(p - b.signum() * delta);
            high = high.max(p - b.signum() * delta);
        }
    } else {
        let d = b * b - a * c;
        if d > 0 {
            // D = (r-q)^2 - (q-p)*(s-r) is at most the squared
            // coordinate range. Test the roots against integer endpoints
            // using 2 * sqrt(D), with a half-unit marker for a non-square.
            let k = (d as u128).isqrt() as i128;
            let twice = 2 * k + i128::from(k * k != d);
            let minimum = interior(-2 * b + twice, 2 * a);
            let maximum = interior(-2 * b - twice, 2 * a);
            if minimum || maximum {
                // At the two stationary points y = (base ± 2 * D * sqrt(D))/a².
                // Round the radical outward before integer floor/ceiling.
                let den = a * a;
                let base = den * p - a * b * c + 2 * b * d;
                let radical = cubic_radical(d as u64);
                if minimum {
                    low = low.min((base - radical).div_euclid(den));
                }
                if maximum {
                    high = high.max(-(-base - radical).div_euclid(den));
                }
            }
        }
    }
    (low as i32, high as i32)
}

pub(super) fn cubic_model_bounds(model: [Point; 4]) -> Rect {
    let (left, right) = cubic_axis_bounds(model.map(|p| p.x));
    let (bottom, top) = cubic_axis_bounds(model.map(|p| p.y));
    Rect::new(left, bottom, right, top)
}

impl Gpi<'_> {
    pub fn arc_params(&self) -> ArcParams {
        self.state.arc
    }
    pub fn set_arc_params(&mut self, params: ArcParams) -> GpiResult<()> {
        self.update_arc_params(params, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_arc_params(&mut self, params: ArcParams, preserve: bool) -> GpiResult<()> {
        if params.is_degenerate() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.update_arc_params(params, preserve)
    }

    fn update_arc_params(&mut self, params: ArcParams, preserve: bool) -> GpiResult<()> {
        if preserve {
            self.push_attribute(crate::SavedAttribute::ArcParams(self.state.arc))?;
        }
        self.state.arc = params;
        Ok(())
    }

    fn curve_piece<F>(
        &mut self, coverage: &mut Option<Coverage>, lo: i32, hi: i32, end: Point, endpoint: CurveEndpoint, point: &F,
    ) -> GpiResult<()>
    where
        F: Fn(i32) -> GpiResult<Point>,
    {
        let mid = lo + (hi - lo) / 2;
        if mid != lo {
            let middle = point(mid)?;
            let a = self.to_device(self.position())?;
            let b = self.to_device(middle)?;
            let c = self.to_device(end)?;
            let bend =
                |x: i32, y: i32, z: i32| (2 * i64::from(y) - i64::from(x) - i64::from(z)).abs();
            if bend(a.x, b.x, c.x) > 1 || bend(a.y, b.y, c.y) > 1 {
                let join = match endpoint {
                    CurveEndpoint::Shared => CurveEndpoint::Shared,
                    _ => CurveEndpoint::Excluded,
                };
                self.curve_piece(coverage, lo, mid, middle, join, point)?;
                return self.curve_piece(coverage, mid, hi, end, endpoint, point);
            }
        }
        let include_end = !matches!(endpoint, CurveEndpoint::Excluded);
        if self.position() != end || include_end {
            self.trace_line(coverage, end, include_end, matches!(endpoint, CurveEndpoint::Shared))?;
        }
        Ok(())
    }

    fn trace_arc(
        &mut self,
        center: Point,
        scale: i32,
        mut angle: i32,
        mut sweep: i32,
    ) -> GpiResult<()> {
        let params = self.state.arc;
        let point = |angle| params.point(center, scale, angle);
        let mut coverage = None;
        while sweep > 0 {
            let step = sweep.min(QUARTER - angle % QUARTER);
            let end = point(angle + step)?;
            self.curve_piece(&mut coverage, angle, angle + step, end, CurveEndpoint::Excluded, &point)?;
            sweep -= step;
            angle = (angle + step) % TURN;
        }
        Ok(())
    }

    pub fn partial_arc(
        &mut self,
        center: Point,
        scale: i32,
        start: i32,
        sweep: i32,
    ) -> GpiResult<()> {
        validate_partial_arc(scale, start, sweep)?;
        self.draw_partial_arc(center, scale, start, sweep)
    }

    pub(crate) fn draw_partial_arc(
        &mut self, center: Point, scale: i32, start: i32, sweep: i32,
    ) -> GpiResult<()> {
        let start = start % TURN;
        let bounds = if sweep > 0 && self.measure_boundaries() && !self.path.capturing() {
            Some(self.state.arc.model_bounds(center, scale, self.state.model, start, sweep)?)
        } else {
            None
        };
        self.line_with_endpoint(self.state.arc.point(center, scale, start)?, false)?;
        self.trace_arc(center, scale, start, sweep)?;
        if let Some(bounds) = bounds {
            self.include_model_bounds(bounds)?;
        }
        Ok(())
    }

    /// Fit the current ellipse geometry through the pen, through, and end points.
    pub fn point_arc(&mut self, through: Point, end: Point) -> GpiResult<()> {
        let start = self.position();
        let params @ ArcParams { p, q, r, s } = self.state.arc;
        let [p, q, r, s] = [p, q, r, s].map(i128::from);
        let determinant = params.determinant();
        let relative = |point: Point| {
            (i128::from(point.x) - i128::from(start.x),
             i128::from(point.y) - i128::from(start.y))
        };
        let (ux, uy) = relative(through);
        let (vx, vy) = relative(end);
        let cross = ux * vy - uy * vx;
        self.to_device(start)?;
        self.to_device(through)?;
        self.to_device(end)?;
        if cross == 0 {
            // A reversal draws both legs, including their shared endpoint.
            if ux * (ux - vx) + uy * (uy - vy) > 0 {
                self.line_with_endpoint(through, true)?;
            }
            return self.line_with_endpoint(end, true);
        }
        if determinant == 0 {
            self.line_with_endpoint(through, false)?;
            return self.line_with_endpoint(end, false);
        }

        // The adjugate removes the shape of ARCPARAMS. Solve for a circle
        // through the origin and two relative points in that coordinate space.
        let circular = |x, y| ((q * x - r * y) as f64, (p * y - s * x) as f64);
        let (ux, uy) = circular(ux, uy);
        let (vx, vy) = circular(vx, vy);
        let u2 = ux * ux + uy * uy;
        let v2 = vx * vx + vy * vy;
        let denominator = 2.0 * determinant as f64 * cross as f64;
        let cx = (u2 * vy - v2 * uy) / denominator;
        let cy = (ux * v2 - vx * u2) / denominator;
        let initial = radial_angle(-cx, -cy);
        let middle = radial_angle(ux - cx, uy - cy);
        let final_angle = radial_angle(vx - cx, vy - cy);
        let direction = if (cross > 0) == (determinant > 0) { 1 } else { -1 };
        let sweep = |from: i32, to: i32| (direction * (to - from)).rem_euclid(TURN);
        let point = |angle: i32| {
            let (cos, sin) = circle((direction * angle).rem_euclid(TURN));
            let gap = (UNIT - cos) as f64 / UNIT as f64;
            let sin = sin as f64 / UNIT as f64;
            let x = cx * gap + cy * sin;
            let y = cy * gap - cx * sin;
            let coordinate = |origin: i32, a: i128, b: i128| {
                let delta = (a as f64 * x + b as f64 * y) / determinant as f64;
                let value = f64::from(origin) + delta;
                if !value.is_finite() {
                    return Err(GpiError::INVALID_PARAMETER);
                }
                let rounded = (value + if value < 0.0 { -0.5 } else { 0.5 }) as i64;
                i32::try_from(rounded).map_err(|_| GpiError::INVALID_PARAMETER)
            };
            Ok(Point::new(coordinate(start.x, p, r)?, coordinate(start.y, s, q)?))
        };

        let middle_offset = sweep(initial, middle);
        let end_offset = middle_offset + sweep(middle, final_angle);
        let mut angle = 0;
        let mut coverage = None;
        for (limit, last, endpoint) in [
            (middle_offset, through, CurveEndpoint::Excluded),
            (end_offset, end, CurveEndpoint::Included),
        ] {
            while limit - angle > QUARTER {
                let next = angle + QUARTER;
                self.curve_piece(&mut coverage, angle, next, point(next)?, CurveEndpoint::Excluded, &point)?;
                angle = next;
            }
            self.curve_piece(&mut coverage, angle, limit, last, endpoint, &point)?;
            angle = limit;
        }
        Ok(())
    }

    // A rational quadratic passes through the specified sharpness division
    // of the line from the chord midpoint to the control point at t = 1/2.
    fn fillet(&mut self, control: Point, end: Point, sharpness: i32) -> GpiResult<()> {
        let start = self.position();
        let world = [start, control, end];
        if sharpness != 0 {
            let bitmap = self.surface.selected_bitmap.is_some()
                && !self.path.capturing()
                && self.surface.metafile_recorder().is_none();
            if (self.path.outline_samples.is_some() || bitmap) && self.scan_fillet(world, sharpness)? {
                return Ok(());
            }
        }
        self.curve_piece(&mut None, 0, ONE, end, CurveEndpoint::Shared, &|t| {
            Ok(fillet_point(world, sharpness, t))
        })
    }

    pub fn poly_fillet(&mut self, points: &[Point]) -> GpiResult<()> {
        if points.len() < 2 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        for (i, pair) in points.windows(2).enumerate() {
            let [control, end] = [pair[0], pair[1]];
            let end = if i + 2 == points.len() {
                end
            } else {
                fillet_midpoint(control, end)
            };
            self.fillet(control, end, QUARTER_ELLIPSE_WEIGHT)?;
        }
        Ok(())
    }

    pub fn poly_fillet_sharp(&mut self, points: &[Point], sharpness: &[i32]) -> GpiResult<()> {
        validate_sharp_fillets(points, sharpness)?;
        for (pair, &w) in points.chunks_exact(2).zip(sharpness) {
            self.fillet(pair[0], pair[1], w)?;
        }
        Ok(())
    }

    pub fn full_arc(&mut self, style: BoxStyle, scale: i32) -> GpiResult<()> {
        validate_arc_scale(scale)?;
        self.draw_full_arc(style, scale)
    }

    pub(crate) fn draw_full_arc(&mut self, style: BoxStyle, scale: i32) -> GpiResult<()> {
        let center = self.position();
        let start = self.state.arc.point(center, scale, 0)?;
        let capture = self.path.capturing();
        if self.path.is_area() && style != BoxStyle::Frame {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let bounds = if self.measure_boundaries() && !capture {
            Some(self.state.arc.model_bounds(center, scale, self.state.model, 0, TURN)?)
        } else {
            None
        };
        let fill = !capture && style != BoxStyle::Frame;
        let old_path = fill.then(|| core::mem::replace(&mut self.path, Path::new()));
        let boundary_enabled = self.boundary_enabled;
        let user_bounds_enabled = self.surface.user_bounds_enabled;
        self.boundary_enabled = false;
        self.surface.user_bounds_enabled = false;
        let result = (|| {
            if fill {
                self.begin_area(FillMode::Winding, style == BoxStyle::FrameFill)?;
            }
            self.set_position(start)?;
            self.trace_arc(center, scale, 0, TURN)?;
            if fill {
                self.end_area()?;
            }
            Ok(())
        })();
        self.boundary_enabled = boundary_enabled;
        self.surface.user_bounds_enabled = user_bounds_enabled;
        if let Some(path) = old_path {
            self.path = path;
        }
        self.set_position(center)?;
        result?;
        if let Some(rect) = bounds {
            self.include_model_bounds(rect)?;
        }
        Ok(())
    }
}
