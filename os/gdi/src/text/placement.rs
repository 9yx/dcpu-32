use crate::raster::sample_coordinate;
use crate::{Error, Mapping, Point, Rect};

const UNIT: i64 = 1 << 20;
const TRIG_UNIT: i64 = 1 << 30;

pub(super) struct Placement {
    mapping: Mapping,
    origin: Point,
    rotation: Option<(Rotation, Rotation)>,
}

impl Placement {
    pub(super) fn new(mapping: Mapping, origin: Point, escapement: i32, orientation: i32) -> Self {
        let escapement = escapement.rem_euclid(3600);
        let orientation = orientation.rem_euclid(3600);
        Self {
            mapping,
            origin,
            rotation: (escapement != 0 || orientation != 0)
                .then(|| (Rotation::new(escapement), Rotation::new(orientation))),
        }
    }

    pub(super) fn start(&self) -> Point {
        if self.rotation.is_some() {
            Point::new(0, 0)
        } else {
            self.origin
        }
    }

    pub(super) fn point(&self, anchor: Point, dx: i32, dy: i32) -> Result<Point, Error> {
        if self.rotation.is_none() {
            return self.mapping.logical_to_device(Point::new(
                anchor.x.checked_add(dx).ok_or(Error::Overflow)?,
                anchor.y.checked_add(dy).ok_or(Error::Overflow)?,
            ));
        }
        let [x, y] = self.subpixel(anchor, i64::from(dx), i64::from(dy))?;
        Ok(Point::new(
            (round_div(x, UNIT)) as i32,
            (round_div(y, UNIT)) as i32,
        ))
    }

    pub(super) fn shape(&self, anchor: Point, rect: Rect) -> Result<Shape, Error> {
        if self.rotation.is_none() {
            return self.mapping.map_rect(rect).map(Shape::Axis);
        }
        let corner = |x: i32, y: i32| {
            self.subpixel(
                anchor,
                i64::from(x) - i64::from(anchor.x),
                i64::from(y) - i64::from(anchor.y),
            )
        };
        let start = corner(rect.left, rect.top)?;
        let right = corner(rect.right, rect.top)?;
        let bottom = corner(rect.left, rect.bottom)?;
        let end = corner(rect.right, rect.bottom)?;
        let corners = [start, right, bottom, end];
        let min = |axis| {
            corners
                .iter()
                .map(|point: &[i64; 2]| point[axis])
                .min()
                .unwrap()
        };
        let max = |axis| {
            corners
                .iter()
                .map(|point: &[i64; 2]| point[axis])
                .max()
                .unwrap()
        };
        let u = subtract(right, start);
        let v = subtract(bottom, start);
        Ok(Shape::Rotated(Quad {
            start,
            u,
            v,
            area: cross(u, v),
            bounds: Rect::new(
                min(0).div_euclid(UNIT) as i32,
                min(1).div_euclid(UNIT) as i32,
                (-(-max(0)).div_euclid(UNIT)) as i32,
                (-(-max(1)).div_euclid(UNIT)) as i32,
            ),
        }))
    }

    fn subpixel(&self, anchor: Point, dx: i64, dy: i64) -> Result<[i64; 2], Error> {
        let (advance, glyph) = self.rotation.as_ref().unwrap();
        let [ax, ay] = advance.apply(i64::from(anchor.x), 0);
        let [gx, gy] = glyph.apply(dx, dy);
        self.mapping.map_subpixel(
            [
                i64::from(self.origin.x) * UNIT + ax + gx,
                i64::from(self.origin.y) * UNIT + ay + gy,
            ],
            UNIT,
        )
    }
}

struct Rotation {
    cos: i64,
    sin: i64,
}

impl Rotation {
    fn new(angle: i32) -> Self {
        let a = i64::from(angle % 900);
        let sin = quarter_sine(a);
        let cos = quarter_sine(900 - a);
        let (cos, sin) = match angle / 900 {
            0 => (cos, sin),
            1 => (-sin, cos),
            2 => (-cos, -sin),
            _ => (sin, -cos),
        };
        Self { cos, sin }
    }

    fn apply(&self, x: i64, y: i64) -> [i64; 2] {
        let divisor = TRIG_UNIT / UNIT;
        // The logical y-axis points down, so positive angles turn counterclockwise.
        [
            round_div(self.cos * x + self.sin * y, divisor),
            round_div(self.cos * y - self.sin * x, divisor),
        ]
    }
}

fn quarter_sine(tenths: i64) -> i64 {
    if tenths == 900 {
        return TRIG_UNIT;
    }
    let x = round_div(tenths * 1_686_629_713, 900); // pi/2 in Q30
    let square = round_div(x * x, TRIG_UNIT);
    // Evaluate sin(x)/x on [0, pi/2] with the Taylor coefficients in Q30.
    let polynomial = [2_959, -213_044, 8_947_849, -178_956_971, TRIG_UNIT]
        .into_iter()
        .fold(-27, |value, coefficient| {
            coefficient + round_div(value * square, TRIG_UNIT)
        });
    round_div(x * polynomial, TRIG_UNIT)
}

fn round_div(value: i64, divisor: i64) -> i64 {
    let half = divisor / 2;
    if value < 0 {
        (value - half) / divisor
    } else {
        (value + half) / divisor
    }
}

pub(super) enum Shape {
    Axis(Rect),
    Rotated(Quad),
}

impl Shape {
    pub(super) fn bounds(&self) -> Rect {
        match self {
            Self::Axis(rect) => rect.normalized(),
            Self::Rotated(quad) => quad.bounds,
        }
    }

    pub(super) fn covers(&self, point: Point) -> bool {
        match self {
            Self::Axis(_) => true, // The caller already clipped to the bounds.
            Self::Rotated(quad) => quad.coordinates(point).is_some(),
        }
    }

    pub(super) fn sample(&self, point: Point, width: i32, height: i32) -> Option<Point> {
        match self {
            Self::Axis(rect) => Some(Point::new(
                sample_coordinate(point.x, rect.left, rect.right, 0, width),
                sample_coordinate(point.y, rect.top, rect.bottom, 0, height),
            )),
            Self::Rotated(quad) => {
                let [u, v] = quad.coordinates(point)?;
                let area = quad.area.abs();
                Some(Point::new(
                    (u * i128::from(width) / area) as i32,
                    (v * i128::from(height) / area) as i32,
                ))
            }
        }
    }
}

pub(super) struct Quad {
    start: [i64; 2],
    u: [i64; 2],
    v: [i64; 2],
    area: i128,
    bounds: Rect,
}

impl Quad {
    fn coordinates(&self, point: Point) -> Option<[i128; 2]> {
        let center = [
            i64::from(point.x) * UNIT + UNIT / 2,
            i64::from(point.y) * UNIT + UNIT / 2,
        ];
        let delta = subtract(center, self.start);
        let sign = self.area.signum();
        let area = self.area.abs();
        let u = sign * cross(delta, self.v);
        let v = sign * cross(self.u, delta);
        (u >= 0 && u < area && v >= 0 && v < area).then_some([u, v])
    }
}

fn subtract(a: [i64; 2], b: [i64; 2]) -> [i64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: [i64; 2], b: [i64; 2]) -> i128 {
    i128::from(a[0]) * i128::from(b[1]) - i128::from(a[1]) * i128::from(b[0])
}
