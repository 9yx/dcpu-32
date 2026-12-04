//! Device-space scan conversion for the rational quadratic arcs in FOCA glyphs.
use super::{fillet_point, ONE};
use crate::{path::OUTLINE_SAMPLE_LIMIT, Gpi, GpiError, GpiResult, Point};

// Extra parameter precision keeps sub-arc controls stable at half-pel boundaries.
const PARAMETER: i128 = 1 << 24;
const MAX_SHARPNESS: i128 = 0xf000;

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
    pub(super) fn outline_fillet(&mut self, world: [Point; 3], sharpness: i32) -> GpiResult<()> {
        let [a, b, c] = world.map(|p| self.to_device(p));
        let (a, b, c) = (a?, b?, c?);
        let device = [a, b, c];
        let span = |points: [i32; 3]| {
            let [a, b, c] = points.map(i64::from);
            a.max(b).max(c) - a.min(b).min(c)
        };
        if span(device.map(|p| p.x)).max(span(device.map(|p| p.y))) > OUTLINE_SAMPLE_LIMIT as i64 {
            return Err(GpiError::CAPACITY);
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

            let rounded = [a, b, c].map(|p| {
                let [x, y] = p.map(|v| (v + i128::from(ONE / 2)).div_euclid(i128::from(ONE)) as i32);
                Point::new(x, y)
            });
            self.scan_outline_fillet(world, sharpness, rounded, (lo, hi), weight)?;
        }
        Ok(())
    }

    fn scan_outline_fillet(
        &mut self,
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
        let samples = self.path.outline_samples.as_mut().ok_or(GpiError::INVALID_PARAMETER)?;
        *samples = samples.checked_sub((dx.abs() + dy.abs()) as usize).ok_or(GpiError::CAPACITY)?;

        let world_at = |t| fillet_point(world, sharpness, (t * i128::from(ONE) / PARAMETER) as i32);
        if steps == 0 || alpha[2] == 0 || num == 0 {
            let world_end = world_at(hi);
            self.capture_line(a, c, world_end)?;
            self.state.position = world_end;
            return Ok(());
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
            let world_end = world_at(lo + (hi - lo) * progress.abs() / steps);
            if from.y == a.y && to.y < from.y && from.x != a.x {
                self.path.mark_outline_upper_row();
            }
            self.capture_line(from, to, world_end)?;
            if to.y == c.y && from.y < to.y && to.x != c.x {
                self.path.mark_outline_upper_row();
            }
            self.state.position = world_end;
            from = to;
        }
        Ok(())
    }
}
