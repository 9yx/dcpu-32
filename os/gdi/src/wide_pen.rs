//! Outline generation for wide pens using the Windows 1.01 GDI nib.

use crate::context::State;
use crate::{DcHandle, DeviceCap, Error, Gdi, LogPen, PenStyle, Point, Rect};

// GDI.EXE auto-data segment 31, offsets 0140 and 0180. The 16 directions
// select vertices clockwise. The small nib repeats its square's corners.
const ROUND_NIB: [(i32, i32); 16] = [
    (-10000, -2360),
    (-8218, -5924),
    (-5924, -8218),
    (-2360, -10000),
    (2360, -10000),
    (5924, -8218),
    (8218, -5924),
    (10000, -2360),
    (10000, 2360),
    (8218, 5924),
    (5924, 8218),
    (2360, 10000),
    (-2360, 10000),
    (-5924, 8218),
    (-8218, 5924),
    (-10000, 2360),
];
const SQUARE_CORNERS: [(i32, i32); 4] = [
    (-10000, -10000),
    (10000, -10000),
    (10000, 10000),
    (-10000, 10000),
];

type Vertex = (i64, i64);

pub(crate) struct WidePen {
    offsets: [Vertex; 16],
    radius: Vertex,
}

impl Gdi<'_> {
    pub(crate) fn wide_pen(
        &self,
        dc: DcHandle,
        state: &State,
        pen: LogPen,
    ) -> Result<Option<WidePen>, Error> {
        Ok(self
            .wide_pen_extent(dc, state, pen)?
            .map(|(width, height)| WidePen::new(width, u64::from(height))))
    }

    pub(crate) fn wide_pen_extent(
        &self,
        dc: DcHandle,
        state: &State,
        pen: LogPen,
    ) -> Result<Option<(u32, u32)>, Error> {
        if pen.style == PenStyle::Null || pen.width.x == 0 {
            return Ok(None);
        }
        let width = state
            .mapping
            .map_delta(Point::new(pen.width.x, 0))?
            .x
            .unsigned_abs();
        if width <= 1 {
            return Ok(None);
        }
        let aspect_x = self.get_device_caps(dc, DeviceCap::AspectX as u32)? as u64;
        let aspect_y = self.get_device_caps(dc, DeviceCap::AspectY as u32)? as u64;
        let height = (u64::from(width) * aspect_x + aspect_y / 2) / aspect_y;
        let height = u32::try_from(height.max(1)).map_err(|_| Error::Overflow)?;
        Ok(Some((width, height)))
    }
}

impl WidePen {
    pub(crate) fn new(width: u32, height: u64) -> Self {
        let scale = |value: i32, measure: i64| {
            (i64::from(value) * measure + 10000 * i64::from(value.signum())) / 20000
        };
        let width = i64::from(width);
        let height = height as i64;
        let offsets = core::array::from_fn(|index| {
            let (x, y) = if width > 5 {
                ROUND_NIB[index]
            } else {
                SQUARE_CORNERS[index / 4]
            };
            (scale(x, width), scale(y, height))
        });
        Self {
            offsets,
            radius: (scale(10000, width), scale(10000, height)),
        }
    }

    pub(crate) fn bounds(&self, rect: Rect) -> Rect {
        let (x, y) = self.radius;
        let clamp = |value: i64| value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        Rect::new(
            clamp(i64::from(rect.left) - x),
            clamp(i64::from(rect.top) - y),
            clamp(i64::from(rect.right) + x),
            clamp(i64::from(rect.bottom) + y),
        )
    }

    /// Evaluate the outline once even where a stroke overlaps itself. The
    /// OEM emits both sides of the outline then fills it with nonzero winding.
    /// Accumulate those edges in place so callers need no path-sized storage.
    pub(crate) fn covers(&self, point: Point, mut path: impl Iterator<Item = Point>) -> bool {
        let Some(mut current) = path.next() else {
            return false;
        };
        let mut front = Side::default();
        let mut back = Side::default();
        let mut incoming = None;
        loop {
            let next = path.next();
            let outgoing = match next {
                Some(next) => direction(current, next),
                None => match incoming {
                    Some(previous) => opposite(previous),
                    None => return false,
                },
            };
            let incoming_dir = incoming.unwrap_or_else(|| opposite(outgoing));
            let turn = outgoing.wrapping_sub(incoming_dir) & 15;
            let vertex = |index: u8| {
                let (x, y) = self.offsets[usize::from(index & 15)];
                (i64::from(current.x) + x, i64::from(current.y) + y)
            };
            if turn <= 8 {
                for offset in 0..=turn {
                    front.push(vertex(incoming_dir + offset), point);
                }
                back.push(vertex(opposite(incoming_dir)), point);
                if turn != 0 {
                    back.push(vertex(opposite(outgoing)), point);
                }
            } else {
                front.push(vertex(incoming_dir), point);
                front.push(vertex(outgoing), point);
                for offset in 0..=16 - turn {
                    back.push(vertex(opposite(incoming_dir).wrapping_sub(offset)), point);
                }
            }
            match next {
                Some(next) => {
                    current = next;
                    incoming = Some(outgoing);
                }
                None => break,
            }
        }
        let (front_first, front_last) = front.ends.unwrap();
        let (back_first, back_last) = back.ends.unwrap();
        front.winding - back.winding
            + crossing(front_last, back_last, point)
            + crossing(back_first, front_first, point)
            != 0
    }
}

fn opposite(direction: u8) -> u8 {
    (direction + 8) & 15
}

// GDI.EXE segment 22:0BFB classifies slopes using a doubled Y delta.
fn direction(from: Point, to: Point) -> u8 {
    let mut x = u64::from(from.x.abs_diff(to.x));
    let mut y = 2 * u64::from(from.y.abs_diff(to.y));
    let mut direction = if to.x < from.x { 15 } else { 0 };
    direction ^= 7;
    if to.y < from.y {
        direction ^= 7;
    }
    if y < x {
        direction ^= 3;
        core::mem::swap(&mut x, &mut y);
    }
    if y / 2 < x {
        direction ^= 1;
    }
    direction
}

#[derive(Default)]
struct Side {
    ends: Option<(Vertex, Vertex)>,
    winding: i64,
}

impl Side {
    fn push(&mut self, vertex: Vertex, point: Point) {
        let ends = self.ends.get_or_insert((vertex, vertex));
        self.winding += crossing(ends.1, vertex, point);
        ends.1 = vertex;
    }
}

fn crossing(from: Vertex, to: Vertex, point: Point) -> i64 {
    let x = i64::from(point.x);
    let y = i64::from(point.y);
    let (low, high, sign) = if from.1 < to.1 {
        (from, to, 1)
    } else {
        (to, from, -1)
    };
    if y < low.1 || y >= high.1 {
        return 0;
    }
    let left = i128::from(high.0 - low.0) * i128::from(y - low.1);
    let right = i128::from(high.1 - low.1) * i128::from(x - low.0);
    if left > right {
        sign
    } else {
        0
    }
}
