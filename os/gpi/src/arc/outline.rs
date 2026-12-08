//! Device-space scan conversion for rational quadratic arcs in bitmaps and FOCA glyphs.
use super::{fillet_point, ONE};
use crate::{coverage::Coverage, path::OUTLINE_SAMPLE_LIMIT, Gpi, GpiError, GpiResult, Point};

// Extra parameter precision keeps sub-arc controls stable at half-pel boundaries.
const PARAMETER: i128 = 1 << 24;
const MAX_SHARPNESS: i128 = 0xf000;
// Cap octant walking even when the entire curve lies beyond the device clip.
const BITMAP_SCAN_SPAN: i64 = 4096;

fn tangent_changes(points: [Point; 3], sharpness: i32) -> ([i128; 10], usize) {
    let mut breaks = [0; 10];
    breaks[1] = PARAMETER;
    let mut len = 2;
    for (x, y) in [(1, 0), (0, 1), (1, 1), (1, -1)] {
        let [p, q, r] = points.map(|p| {
            i128::from(x) * i128::from(p.x) + i128::from(y) * i128::from(p.y)
        });
        let p_q = i128::from(sharpness) * (q - p);
        let p_r = i128::from(ONE) * (r - p);
        let q_r = i128::from(sharpness) * (r - q);
        let a = p_q - p_r + q_r;
        let b = p_r - 2 * p_q;
        let derivative = |t| (a * t + b * PARAMETER) * t + p_q * PARAMETER * PARAMETER;
        let turning = if a == 0 {
            0
        } else {
            (-b * PARAMETER / (2 * a)).clamp(0, PARAMETER)
        };
        for (mut lo, mut hi) in [(0, turning), (turning, PARAMETER)] {
            let sign = derivative(lo).signum();
            if sign == 0 || sign * derivative(hi).signum() >= 0 {
                continue;
            }
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                if derivative(mid).signum() == sign {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            breaks[len] = hi;
            len += 1;
        }
    }
    breaks[..len].sort_unstable();
    (breaks, len)
}

// A bounded rational approximation to the squared weight keeps the implicit
// conic and the half-pel decisions in integer arithmetic.
fn weight_ratio(sharpness: i128) -> (i128, i128) {
    let square = sharpness * sharpness;
    let (mut lower, mut upper) = ((0, 1), (1, 0));
    loop {
        let (num, den) = (lower.0 + upper.0, lower.1 + upper.1);
        let below = num * i128::from(ONE).pow(2) <= den * square;
        if num > 15 || den > 25 {
            return if below { upper } else { lower };
        }
        if below {
            lower = (num, den);
        } else {
            upper = (num, den);
        }
    }
}

impl Gpi<'_> {
    pub(super) fn scan_fillet(&mut self, world: [Point; 3], sharpness: i32) -> GpiResult<bool> {
        let outline = self.path.outline_samples.is_some();
        let device = match world.map(|p| self.to_device(p)) {
            [Ok(a), Ok(b), Ok(c)] => [a, b, c],
            [a, b, c] if outline => [a?, b?, c?],
            _ => return Ok(false),
        };
        let span = |points: [i32; 3]| {
            let [a, b, c] = points.map(i64::from);
            a.max(b).max(c) - a.min(b).min(c)
        };
        let span = span(device.map(|p| p.x)).max(span(device.map(|p| p.y)));
        if outline {
            if span > OUTLINE_SAMPLE_LIMIT as i64 {
                return Err(GpiError::CAPACITY);
            }
        } else if span > BITMAP_SCAN_SPAN {
            return Ok(false);
        }

        // Restrict the homogeneous quadratic to each subinterval using its
        // polar form. Its middle control uses both subinterval endpoints.
        let blossom = |u, v| {
            let weights = [
                (PARAMETER - u) * (PARAMETER - v) * i128::from(ONE),
                ((PARAMETER - u) * v + u * (PARAMETER - v)) * i128::from(sharpness),
                u * v * i128::from(ONE),
            ];
            let weight: i128 = weights.iter().sum();
            let coordinate = |points: [i32; 3]| {
                let sum: i128 = weights.iter().zip(points).map(|(w, p)| w * i128::from(p)).sum();
                (sum * i128::from(ONE) + weight / 2).div_euclid(weight)
            };
            let position = [coordinate(device.map(|p| p.x)), coordinate(device.map(|p| p.y))];
            (position, weight / PARAMETER)
        };
        let (breaks, count) = tangent_changes(device, sharpness);
        let round = |position: [i128; 2]| {
            let [x, y] = position.map(|value| {
                (value + i128::from(ONE / 2)).div_euclid(i128::from(ONE)) as i32
            });
            Point::new(x, y)
        };
        let bounds = if !outline && self.measure_boundaries() {
            // The octant endpoints include the extrema. Invert the entire
            // device rectangle before drawing, even when the curve is clipped.
            let mut device_bounds = crate::EMPTY_BOUNDARY;
            for &t in &breaks[..count] {
                let point = round(blossom(t, t).0);
                device_bounds = device_bounds.enclosing(crate::point_bounds(&[point]));
            }
            Some(self.model_bounds_of_device_pels(device_bounds)?)
        } else {
            None
        };
        let mut coverage = None;
        for pair in breaks[..count].windows(2) {
            let (lo, hi) = (pair[0], pair[1]);
            if lo == hi {
                continue;
            }
            let [(a, wa), (b, wb), (c, wc)] = [blossom(lo, lo), blossom(lo, hi), blossom(hi, hi)];
            let w = (wa * wc).isqrt();
            let mut weight = (wb * i128::from(ONE) + w / 2) / w;
            if weight > MAX_SHARPNESS {
                let offset = |axis: usize| (a[axis] + c[axis]) / 2 - b[axis];
                let displacement = offset(0).pow(2) + offset(1).pow(2);
                // The weight may be reduced for a short arc where the
                // displacement of the conic remains below the raster tolerance.
                let tolerance = (weight + i128::from(ONE))
                    * (MAX_SHARPNESS + i128::from(ONE))
                    * i128::from(ONE).pow(2);
                if (weight - MAX_SHARPNESS).pow(2) * displacement <= tolerance {
                    weight = MAX_SHARPNESS;
                }
            }

            let rounded = [a, b, c].map(round);
            self.scan_fillet_octant(&mut coverage, world, sharpness, rounded, (lo, hi), weight)?;
        }
        self.state.position = world[2];
        if let Some(bounds) = bounds {
            self.include_model_bounds(bounds)?;
        }
        if !outline && (!self.display_enabled || self.picking.is_some()) {
            self.state.line_joint = None;
        }
        Ok(true)
    }

    fn scan_fillet_octant(
        &mut self,
        coverage: &mut Option<Coverage>,
        world: [Point; 3],
        sharpness: i32,
        [a, b, c]: [Point; 3],
        (lo, hi): (i128, i128),
        weight: i128,
    ) -> GpiResult<()> {
        // Barycentric coordinates have the same common denominator. At a
        // candidate midpoint the conic is den*beta² - 4*num*alpha*gamma = 0.
        let opposite_edge = |p: Point, q: Point| {
            let (px, py) = (i128::from(p.x) - i128::from(a.x), i128::from(p.y) - i128::from(a.y));
            let (qx, qy) = (i128::from(q.x) - i128::from(a.x), i128::from(q.y) - i128::from(a.y));
            [py - qy, qx - px, 2 * (px * qy - py * qx)]
        };
        let [alpha, beta, gamma] = [opposite_edge(b, c), opposite_edge(c, a), opposite_edge(a, b)];
        let (num, den) = weight_ratio(weight);
        let (dx, dy) = (i64::from(c.x) - i64::from(a.x), i64::from(c.y) - i64::from(a.y));
        let x_major = dx.abs() >= dy.abs();
        let steps = i128::from(dx.abs().max(dy.abs()));
        let outline = self.path.outline_samples.is_some();
        if let Some(samples) = &mut self.path.outline_samples {
            *samples = samples.checked_sub((dx.abs() + dy.abs()) as usize).ok_or(GpiError::CAPACITY)?;
        }

        let world_at = |t| fillet_point(world, sharpness, (t * i128::from(ONE) / PARAMETER) as i32);
        if steps == 0 || alpha[2] == 0 || num == 0 {
            return self.fillet_scan_line(coverage, a, c, || world_at(hi));
        }
        let dx = dx.signum() as i32;
        let dy = dy.signum() as i32;
        let mut from = a;
        while from != c {
            let advance_x = from.y == c.y || x_major && from.x != c.x;
            let mut to = from;
            if advance_x {
                to.x += dx;
            } else {
                to.y += dy;
            }
            if (advance_x && to.y != c.y) || (!advance_x && to.x != c.x) {
                let minor = usize::from(advance_x);
                let step = i128::from(if advance_x { dy } else { dx });
                let x = 2 * (i128::from(to.x) - i128::from(a.x)) + if advance_x { 0 } else { step };
                let y = 2 * (i128::from(to.y) - i128::from(a.y)) + if advance_x { step } else { 0 };
                let eval = |edge: [i128; 3]| edge[0] * x + edge[1] * y + edge[2];
                let (u, v, w) = (eval(alpha), eval(beta), eval(gamma));
                let error = den * v * v - 4 * num * u * w;
                let gradient = 2 * den * v * beta[minor]
                    - 4 * num * (u * gamma[minor] + w * alpha[minor]);
                if error.signum() * gradient.signum() * step < 0 {
                    if advance_x {
                        to.y += dy;
                    } else {
                        to.x += dx;
                    }
                }
            }
            let progress = if x_major {
                i128::from(to.x) - i128::from(a.x)
            } else {
                i128::from(to.y) - i128::from(a.y)
            };
            if outline && from.y == a.y && to.y < from.y && from.x != a.x {
                self.path.mark_outline_upper_row();
            }
            self.fillet_scan_line(coverage, from, to, || world_at(lo + (hi - lo) * progress.abs() / steps))?;
            if outline && to.y == c.y && from.y < to.y && to.x != c.x {
                self.path.mark_outline_upper_row();
            }
            from = to;
        }
        Ok(())
    }

    fn fillet_scan_line(
        &mut self, coverage: &mut Option<Coverage>, start: Point, end: Point, world_end: impl FnOnce() -> Point,
    ) -> GpiResult<()> {
        if self.path.outline_samples.is_some() {
            let world_end = world_end();
            self.capture_line(start, end, world_end)?;
            self.state.position = world_end;
        } else {
            self.raster_line(coverage, start, end, self.state.line_joint == Some(start), true)?;
            self.state.line_joint = Some(end);
        }
        Ok(())
    }
}
