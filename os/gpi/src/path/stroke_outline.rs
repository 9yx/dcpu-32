//! Materialize each stroked figure so that another stroke follows its boundary.
use super::{
    stroke_bounds::length, GpiError, GpiResult, LineEnd, LineJoin, Path, Point, Stroke,
    FIGURE_END_CLOSED, FIGURE_START, LIMIT, ZERO,
};

type Vector = (f64, f64);

fn direction(a: Point, b: Point) -> Vector {
    let delta = (f64::from(b.x) - f64::from(a.x), f64::from(b.y) - f64::from(a.y));
    let size = length(delta);
    (delta.0 / size, delta.1 / size)
}

fn left((x, y): Vector) -> Vector {
    (-y, x)
}

fn opposite((x, y): Vector) -> Vector {
    (-x, -y)
}

fn dot(a: Vector, b: Vector) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

struct Contour<'a> {
    path: &'a mut Path,
    start: usize,
    radius: f64,
}

impl<'a> Contour<'a> {
    fn new(path: &'a mut Path, radius: f64) -> Self {
        Self { start: path.len, path, radius }
    }

    fn push(&mut self, p: Point, offset: Vector) -> GpiResult<()> {
        // The driver materializes widened coordinates on the device grid.
        let axis = |coordinate, delta| -> GpiResult<i32> {
            let value = f64::from(coordinate) + self.radius * delta + 0.25;
            if !(f64::from(i32::MIN)..(f64::from(i32::MAX) + 1.0)).contains(&value) {
                return Err(GpiError::INVALID_PARAMETER);
            }
            let integer = value as i32;
            Ok(integer - i32::from(f64::from(integer) > value))
        };
        let p = Point::new(axis(p.x, offset.0)?, axis(p.y, offset.1)?);
        let index = self.path.len;
        if index > self.start && self.path.vertices[index - 1] == p {
            return Ok(());
        }
        let slot = self.path.vertices.get_mut(index).ok_or(GpiError::CAPACITY)?;
        *slot = p;
        self.path.flags[index] = if index == self.start { FIGURE_START } else { 0 };
        self.path.len += 1;
        Ok(())
    }

    fn arc(&mut self, p: Point, first: Vector, last: Vector) -> GpiResult<()> {
        let chord_midpoint = ((first.0 + last.0) / 2.0, (first.1 + last.1) / 2.0);
        let scale = length(chord_midpoint);
        if scale > 0.0 && self.radius * (1.0 - scale) > 0.25 {
            let middle = (chord_midpoint.0 / scale, chord_midpoint.1 / scale);
            self.arc(p, first, middle)?;
            self.arc(p, middle, last)
        } else {
            self.push(p, last)
        }
    }

    fn half_circle(&mut self, p: Point, first: Vector, outward: Vector) -> GpiResult<()> {
        self.arc(p, first, outward)?;
        self.arc(p, outward, opposite(first))
    }

    fn join(&mut self, p: Point, incoming: Vector, outgoing: Vector, join: LineJoin) -> GpiResult<()> {
        let first = left(incoming);
        let last = left(outgoing);
        let turn = dot(first, outgoing);
        let cosine = dot(incoming, outgoing);
        let divisor = 1.0 + cosine;
        if divisor < 1e-10 {
            self.push(p, first)?;
            return if join == LineJoin::Round {
                self.half_circle(p, first, incoming)
            } else {
                self.push(p, last)
            };
        }
        if (turn >= 0.0 || join == LineJoin::Mitre) && divisor >= 0.02 {
            return self.push(p, ((first.0 + last.0) / divisor, (first.1 + last.1) / divisor));
        }
        self.push(p, first)?;
        if join == LineJoin::Round {
            self.arc(p, first, last)
        } else {
            self.push(p, last)
        }
    }

    fn open_side(&mut self, mut points: impl Iterator<Item = Point>, stroke: Stroke) -> GpiResult<()> {
        let Some(point) = points.next() else { return Ok(()); };
        let Some(mut next) = points.next() else { return Ok(()); };
        let mut tangent = direction(point, next);
        let extension = f64::from(u8::from(stroke.end == LineEnd::Square));
        let normal = left(tangent);
        self.push(point, (normal.0 - extension * tangent.0, normal.1 - extension * tangent.1))?;
        for end in points {
            let outgoing = direction(next, end);
            self.join(next, tangent, outgoing, stroke.join)?;
            next = end;
            tangent = outgoing;
        }
        let normal = left(tangent);
        self.push(next, (normal.0 + extension * tangent.0, normal.1 + extension * tangent.1))?;
        if stroke.end == LineEnd::Round {
            self.half_circle(next, normal, tangent)?;
        }
        Ok(())
    }

    fn closed_side(&mut self, mut points: impl DoubleEndedIterator<Item = Point>, join: LineJoin) -> GpiResult<()> {
        let Some(last) = points.next_back() else { return Ok(()); };
        let Some(first) = points.next() else { return Ok(()); };
        let mut point = first;
        let mut incoming = direction(last, first);
        for next in points.chain([last, first]) {
            let outgoing = direction(point, next);
            self.join(point, incoming, outgoing, join)?;
            incoming = outgoing;
            point = next;
        }
        Ok(())
    }

    fn finish(mut self) -> GpiResult<()> {
        if self.path.len - self.start < 3 {
            self.path.len = self.start;
        } else {
            self.push(self.path.vertices[self.start], (0.0, 0.0))?;
            self.path.flags[self.path.len - 1] = FIGURE_END_CLOSED;
        }
        Ok(())
    }
}

pub(super) fn trace(source: &Path, stroke: Stroke) -> GpiResult<Path> {
    let mut outline = Path::new();
    if stroke.diameter == 0 {
        return Ok(outline);
    }
    let radius = f64::from(stroke.diameter) / 2.0;
    for (figure, closed) in source.figures() {
        let mut vertices = [ZERO; LIMIT];
        let mut count = 0;
        for &p in figure {
            if count == 0 || p != vertices[count - 1] {
                vertices[count] = p;
                count += 1;
            }
        }
        if closed && count > 1 && vertices[0] == vertices[count - 1] {
            count -= 1;
        }
        let points = &vertices[..count];
        let mut contour = Contour::new(&mut outline, radius);
        if let [point] = points {
            match stroke.end {
                LineEnd::Flat => (),
                LineEnd::Square => {
                    for offset in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                        contour.push(*point, offset)?;
                    }
                }
                LineEnd::Round => {
                    contour.push(*point, (1.0, 0.0))?;
                    contour.half_circle(*point, (1.0, 0.0), (0.0, 1.0))?;
                    contour.half_circle(*point, (-1.0, 0.0), (0.0, -1.0))?;
                }
            }
        } else if closed {
            contour.closed_side(points.iter().copied(), stroke.join)?;
            contour.finish()?;
            contour = Contour::new(&mut outline, radius);
            contour.closed_side(points.iter().rev().copied(), stroke.join)?;
        } else {
            contour.open_side(points.iter().copied(), stroke)?;
            contour.open_side(points.iter().rev().copied(), stroke)?;
        }
        contour.finish()?;
    }
    Ok(outline)
}
