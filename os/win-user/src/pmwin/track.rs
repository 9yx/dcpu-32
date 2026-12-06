use crate::Point;

use super::RectL;

pub const TF_LEFT: u32 = 0x0001;
pub const TF_TOP: u32 = 0x0002;
pub const TF_RIGHT: u32 = 0x0004;
pub const TF_BOTTOM: u32 = 0x0008;
pub const TF_MOVE: u32 = TF_LEFT | TF_TOP | TF_RIGHT | TF_BOTTOM;
pub const TF_SETPOINTERPOS: u32 = 0x0010;
pub const TF_GRID: u32 = 0x0020;
pub const TF_STANDARD: u32 = 0x0040;
pub const TF_ALLINBOUNDARY: u32 = 0x0080;
pub const TF_VALIDATETRACKRECT: u32 = 0x0100;
pub const TF_PARTINBOUNDARY: u32 = 0x0200;
pub const TF_OPTIONS: u32 = 0x03ff;
pub const SV_TRACKRECTLEVEL: i16 = 46;

/// The native 32-bit TRACKINFO layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct TrackInfo {
    pub border: Point,
    pub grid: Point,
    pub keyboard: Point,
    pub track: RectL,
    pub boundary: RectL,
    pub minimum: Point,
    pub maximum: Point,
    pub flags: u32,
}

/// Geometry for a drag, relative to the pointer position at capture.
pub struct RectTracking {
    x: Axis,
    y: Axis,
    pub border: Point,
    pub keyboard: Point,
}

impl RectTracking {
    pub fn new(info: TrackInfo, default_cell: Point) -> Option<Self> {
        if info.flags & !TF_OPTIONS != 0
            || info.flags & (TF_ALLINBOUNDARY | TF_PARTINBOUNDARY) == (TF_ALLINBOUNDARY | TF_PARTINBOUNDARY)
            || info.flags & TF_MOVE == 0 && info.flags & TF_VALIDATETRACKRECT == 0
        {
            return None;
        }
        let all = info.flags & TF_ALLINBOUNDARY != 0;
        let standard = info.flags & TF_STANDARD != 0;
        let grid = info.flags & TF_GRID != 0;
        let moving = info.flags & TF_MOVE == TF_MOVE;
        let border = Point::new(info.border.x.max(1), info.border.y.max(1));
        let x = Axis::new(
            (info.track.left, info.track.right), (info.boundary.left, info.boundary.right),
            (info.minimum.x, info.maximum.x), border.x, positive_or(info.grid.x, default_cell.x),
            (moving, info.flags & TF_LEFT != 0, info.flags & TF_RIGHT != 0), (all, standard, grid),
        )?;
        let y = Axis::new(
            (info.track.bottom, info.track.top), (info.boundary.bottom, info.boundary.top),
            (info.minimum.y, info.maximum.y), border.y, positive_or(info.grid.y, default_cell.y),
            (moving, info.flags & TF_BOTTOM != 0, info.flags & TF_TOP != 0), (all, standard, grid),
        )?;
        Some(Self { x, y, border, keyboard: Point::new(
            positive_or(info.keyboard.x, default_cell.x), positive_or(info.keyboard.y, default_cell.y),
        ) })
    }

    pub fn rectangle(&self, delta: Point) -> RectL {
        let (left, right) = self.x.drag(i64::from(delta.x));
        let (bottom, top) = self.y.drag(i64::from(delta.y));
        RectL::new(left, bottom, right, top)
    }

    pub fn anchor(&self, rect: RectL) -> Point {
        Point::new(self.x.anchor(rect.left, rect.right), self.y.anchor(rect.bottom, rect.top))
    }
}

fn positive_or(value: i32, fallback: i32) -> i32 {
    if value > 0 { value } else { fallback.max(1) }
}

#[derive(Clone, Copy)]
struct Axis {
    start: (i64, i64),
    boundary: (i64, i64),
    limits: (i64, i64),
    border: i64,
    step: i64,
    unit: i64,
    moving: bool,
    near: bool,
    far: bool,
    all: bool,
}

impl Axis {
    fn new(
        (start, end): (i32, i32), (lower, upper): (i32, i32), (min, max): (i32, i32),
        border: i32, grid: i32, (moving, near, far): (bool, bool, bool),
        (all, standard, track_grid): (bool, bool, bool),
    ) -> Option<Self> {
        let (lower, upper) = (i64::from(lower), i64::from(upper));
        if lower >= upper || min < 0 || max < 0 { return None; }
        let border = i64::from(border);
        let unit = if standard { border } else { 1 };
        let step = if track_grid { round_to(i64::from(grid), unit).max(unit) } else { 1 };
        let max = if max == 0 { i64::from(i32::MAX) } else { i64::from(max) };
        let mut limits = (ceil_to(i64::from(min).max(unit), unit), max.div_euclid(unit) * unit);
        if all { limits.1 = limits.1.min((upper - lower).div_euclid(unit) * unit); }
        if limits.0 > limits.1 { return None; }
        let size = round_to((i64::from(end) - i64::from(start)).max(unit), unit).clamp(limits.0, limits.1);
        let axis = Self { start: (0, 0), boundary: (lower, upper), limits, border, step,
            unit, moving, near, far, all };
        let low = if !moving && near && !far { i64::from(end) - size } else { i64::from(start) };
        let low = axis.place(low, size, false);
        Some(Self { start: (low, low + size), ..axis })
    }

    fn place(self, low: i64, size: i64, snapped: bool) -> i64 {
        let (near, far) = self.boundary;
        let visible = size.min(self.border).min(far - near);
        let (min, max) = if self.all { (near, far - size) } else {
            (near + visible - size, far - visible)
        };
        self.clamp_coordinate(low, min, max, if snapped { self.step } else { 1 })
    }

    fn clamp_coordinate(self, value: i64, min: i64, max: i64, step: i64) -> i64 {
        let origin = self.boundary.0;
        let low = origin + ceil_to(min - origin, step);
        let high = origin + (max - origin).div_euclid(step) * step;
        if low <= high { (origin + round_to(value - origin, step)).clamp(low, high) }
        else { value.clamp(min, max) }
    }

    fn drag(self, delta: i64) -> (i32, i32) {
        let (mut low, mut high) = self.start;
        let (near, far) = self.boundary;
        let (min, max) = self.limits;
        let visible = self.border.min(far - near).min(min);
        if delta != 0 {
            if self.moving || self.near && self.far {
                let size = high - low;
                low = self.place(low + delta, size, true);
                high = low + size;
            } else if self.near {
                let min = if self.all { min } else { ceil_to(min.max(high - far + visible), self.unit) };
                let max = if self.all { max.min((high - near).div_euclid(self.unit) * self.unit) } else { max };
                if min <= max {
                    let width = high - self.clamp_coordinate(low + delta, high - max, high - min, self.step);
                    low = high - round_to(width, self.unit).clamp(min, max);
                }
            } else if self.far {
                let min = if self.all { min } else { ceil_to(min.max(near + visible - low), self.unit) };
                let max = if self.all { max.min((far - low).div_euclid(self.unit) * self.unit) } else { max };
                if min <= max {
                    let width = self.clamp_coordinate(high + delta, low + min, low + max, self.step) - low;
                    high = low + round_to(width, self.unit).clamp(min, max);
                }
            }
        }
        (narrow(low), narrow(high))
    }

    fn anchor(self, low: i32, high: i32) -> i32 {
        match (self.moving, self.near, self.far) {
            (false, true, false) => low,
            (false, false, true) => high,
            _ => narrow((i64::from(low) + i64::from(high)).div_euclid(2)),
        }
    }
}

fn ceil_to(value: i64, step: i64) -> i64 {
    (value + step - 1).div_euclid(step) * step
}

fn round_to(value: i64, step: i64) -> i64 {
    (value + step / 2).div_euclid(step) * step
}

fn narrow(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracking(flags: u32) -> RectTracking {
        RectTracking::new(TrackInfo {
            border: Point::new(2, 2), grid: Point::new(8, 8), keyboard: Point::new(5, 6),
            track: RectL::new(20, 20, 44, 44), boundary: RectL::new(0, 0, 100, 100),
            minimum: Point::new(8, 8), maximum: Point::new(60, 60), flags,
        }, Point::new(8, 7)).unwrap()
    }

    #[test]
    fn moving_preserves_dimensions_and_applies_the_selected_boundary() {
        let all = tracking(TF_MOVE | TF_ALLINBOUNDARY);
        assert_eq!(all.rectangle(Point::new(1000, -1000)), RectL::new(76, 0, 100, 24));
        let partial = tracking(TF_MOVE | TF_PARTINBOUNDARY);
        assert_eq!(partial.rectangle(Point::new(1000, -1000)), RectL::new(98, -22, 122, 2));
    }

    #[test]
    fn validation_expands_an_undersized_rectangle_from_the_tracked_edge() {
        let track = RectTracking::new(TrackInfo {
            track: RectL::new(20, 20, 24, 24), boundary: RectL::new(0, 0, 70, 70),
            minimum: Point::new(12, 12), maximum: Point::new(60, 60),
            flags: TF_LEFT | TF_ALLINBOUNDARY | TF_VALIDATETRACKRECT, ..TrackInfo::default()
        }, Point::new(8, 7)).unwrap();
        assert_eq!(track.rectangle(Point::new(0, 0)), RectL::new(12, 20, 24, 32));
    }

    #[test]
    fn resize_keeps_opposite_edges_fixed_and_applies_grid_and_size_limits() {
        let resize = tracking(TF_RIGHT | TF_BOTTOM | TF_GRID | TF_ALLINBOUNDARY);
        assert_eq!(resize.rectangle(Point::new(7, -3)), RectL::new(20, 16, 48, 44));
        assert_eq!(resize.rectangle(Point::new(-1000, 1000)), RectL::new(20, 32, 32, 44));
        assert_eq!(resize.rectangle(Point::new(1000, -1000)), RectL::new(20, 0, 80, 44));
        assert_eq!(resize.anchor(RectL::new(20, 16, 48, 44)), Point::new(48, 16));
    }
}
