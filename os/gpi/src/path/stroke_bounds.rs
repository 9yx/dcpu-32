use super::{join_planes, visit_stroke, Gpi, LineEnd, LineJoin, Path, Point, Rect, Stroke, StrokePart, NORMAL_UNIT};

type Vector = (f64, f64);

fn dot(a: Vector, b: Vector) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

pub(super) fn length(v: Vector) -> f64 {
    let scale = v.0.abs().max(v.1.abs());
    if scale == 0.0 {
        return 0.0;
    }
    // Scale into a fixed-point unit vector before taking the integer root,
    // keeping full float precision without relying on a host math library.
    const UNIT: f64 = (1u64 << 53) as f64;
    let x = (v.0 / scale * UNIT) as i128;
    let y = (v.1 / scale * UNIT) as i128;
    (x * x + y * y).isqrt() as f64 / UNIT * scale
}

fn advance(p: Vector, direction: Vector, distance: f64) -> Vector {
    (p.0 + direction.0 * distance, p.1 + direction.1 * distance)
}

fn coords(p: Point) -> Vector {
    (f64::from(p.x), f64::from(p.y))
}

struct Bounds {
    axes: [Vector; 2],
    origin: Vector,
    low: [f64; 2],
    high: [f64; 2],
}

impl Bounds {
    fn new(ps: &Gpi<'_>) -> Option<Self> {
        let viewport = ps.page_viewport();
        let x_scale = f64::from(ps.page_size.x) / (f64::from(viewport.right) - f64::from(viewport.left));
        let y_scale = f64::from(ps.page_size.y) / (f64::from(viewport.top) - f64::from(viewport.bottom));
        if !(x_scale.is_finite() && y_scale.is_finite()) || x_scale == 0.0 || y_scale == 0.0 {
            return None;
        }
        let unmap = |mut p: Vector, position: bool| {
            for matrix in [ps.state.default_view, ps.state.view] {
                let [a, b, _, c, d, _, tx, ty, _] = matrix.0.map(i128::from);
                let determinant = (a * d - b * c) as f64;
                if determinant == 0.0 {
                    return None;
                }
                if position {
                    p = (p.0 - tx as f64, p.1 - ty as f64);
                }
                let factor = 65536.0 / determinant;
                p = ((p.0 * d as f64 - p.1 * c as f64) * factor,
                     (p.1 * a as f64 - p.0 * b as f64) * factor);
            }
            Some(p)
        };
        let x = unmap((x_scale, 0.0), false)?;
        let y = unmap((0.0, y_scale), false)?;
        Some(Self {
            axes: [(x.0, y.0), (x.1, y.1)],
            origin: unmap((-f64::from(viewport.left) * x_scale, -f64::from(viewport.bottom) * y_scale), true)?,
            low: [f64::INFINITY; 2],
            high: [f64::NEG_INFINITY; 2],
        })
    }

    fn include(&mut self, p: Vector) {
        for (i, axis) in self.axes.into_iter().enumerate() {
            let value = dot(axis, p);
            self.low[i] = self.low[i].min(value);
            self.high[i] = self.high[i].max(value);
        }
    }

    fn round_end(&mut self, center: Vector, outward: Vector, radius: f64) {
        for (i, axis) in self.axes.into_iter().enumerate() {
            let value = dot(axis, center);
            let reach = radius * length(axis);
            let alignment = dot(axis, outward);
            if alignment <= 0.0 {
                self.low[i] = self.low[i].min(value - reach);
            }
            if alignment >= 0.0 {
                self.high[i] = self.high[i].max(value + reach);
            }
        }
    }

    fn edge(&mut self, start: Vector, end: Vector, first: LineEnd, last: LineEnd, radius: f64) {
        let delta = (end.0 - start.0, end.1 - start.1);
        let size = length(delta);
        if size == 0.0 {
            match first {
                LineEnd::Flat => (),
                LineEnd::Square => {
                    for x in [-radius, radius] {
                        for y in [-radius, radius] {
                            self.include((start.0 + x, start.1 + y));
                        }
                    }
                }
                LineEnd::Round => self.round_end(start, (0.0, 0.0), radius),
            }
            return;
        }
        let tangent = (delta.0 / size, delta.1 / size);
        let normal = (-tangent.1, tangent.0);
        for (p, end, outward) in [(start, first, -1.0), (end, last, 1.0)] {
            let corner = if end == LineEnd::Square { advance(p, tangent, outward * radius) } else { p };
            self.include(advance(corner, normal, radius));
            self.include(advance(corner, normal, -radius));
            if end == LineEnd::Round {
                self.round_end(p, (outward * tangent.0, outward * tangent.1), radius);
            }
        }
    }

    fn join(&mut self, a: Point, b: Point, c: Point, join: LineJoin, radius: f64) {
        let delta = |a: Point, b: Point| (i128::from(b.x) - i128::from(a.x), i128::from(b.y) - i128::from(a.y));
        let incoming = delta(a, b);
        let outgoing = delta(b, c);
        let turn = (incoming.0 * outgoing.1 - incoming.1 * outgoing.0).signum();
        if turn == 0 {
            return;
        }
        let (first, second, cosine, mitre) = join_planes(incoming, outgoing, turn, join);
        let unit = NORMAL_UNIT as f64;
        let normal = |(x, y): (i128, i128)| (x as f64 / unit, y as f64 / unit);
        let first = normal(first);
        let second = normal(second);
        let center = coords(b);
        for (dx, dy) in [incoming, outgoing] {
            let direction = ((turn * dy) as f64, (-turn * dx) as f64);
            let a = dot(first, direction);
            let b = dot(second, direction);
            let (limit, projection) = if mitre {
                (radius, a.max(b))
            } else {
                (radius * (1.0 + cosine as f64 / (unit * unit)), a + b)
            };
            if projection > 0.0 {
                let guard = 10.0 * radius / direction.0.abs().max(direction.1.abs());
                self.include(advance(center, direction, (limit / projection).min(guard)));
            }
        }
        let determinant = first.0 * second.1 - first.1 * second.0;
        if mitre && determinant != 0.0 {
            self.include(advance(center, (second.1 - first.1, first.0 - second.0), radius / determinant));
        }
    }

    fn finish(self) -> Option<Rect> {
        // The measured 4.99 envelopes round both model edges down with a
        // quarter-unit bias, including after a rotated or scaled view.
        let round = |value: f64| {
            let value = value + 0.25;
            if !(f64::from(i32::MIN)..(f64::from(i32::MAX) + 1.0)).contains(&value) {
                return None;
            }
            let integer = value as i32;
            Some(integer - i32::from(f64::from(integer) > value))
        };
        Some(Rect::new(
            round(self.low[0] + self.origin.0)?,
            round(self.low[1] + self.origin.1)?,
            round(self.high[0] + self.origin.0)?,
            round(self.high[1] + self.origin.1)?,
        ))
    }
}

pub(super) fn model_bounds(ps: &Gpi<'_>, path: &Path, stroke: Stroke) -> Option<Rect> {
    if stroke.diameter == 0 {
        return None;
    }
    let radius = f64::from(stroke.diameter) / 2.0;
    let mut bounds = Bounds::new(ps)?;
    for (figure, closed) in path.figures() {
        visit_stroke(figure, closed, stroke.end, stroke.join, |part| {
            match part {
                StrokePart::Edge(a, b, first, last) => bounds.edge(coords(a), coords(b), first, last, radius),
                StrokePart::Join(a, b, c) => bounds.join(a, b, c, stroke.join, radius),
            }
            false
        });
    }
    bounds.finish()
}
