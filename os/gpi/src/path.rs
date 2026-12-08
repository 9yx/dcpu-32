//! Device-space line figures captured between GPI path and area brackets.
use crate::{BoxStyle, Gpi, GpiError, GpiResult, Point, Rect, EMPTY_BOUNDARY};
pub use dcpu32_gdi::FillMode;

mod stroke_bounds;
mod stroke_outline;
mod vector_fill;

pub const MPATH_STROKE: i32 = 6;

const FIGURE_START: u8 = 1;
const FIGURE_END_CLOSED: u8 = 2;
const OUTLINE_UPPER_ROW: u8 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum LineEnd {
    Flat = 1,
    Square = 2,
    Round = 3,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub(crate) enum LineJoin {
    Bevel = 1,
    Round = 2,
    Mitre = 3,
}

const LIMIT: usize = 128;
pub(crate) const OUTLINE_SAMPLE_LIMIT: usize = 4 * LIMIT;
const ZERO: Point = Point::new(0, 0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bracket {
    Empty,
    Path,
    Ready,
    Widened(Stroke),
    Area(FillMode, bool),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stroke {
    diameter: i32,
    end: LineEnd,
    join: LineJoin,
}

impl Stroke {
    fn bounds(self, path: &Path) -> Rect {
        if self.diameter == 0 {
            return Rect::default();
        }
        let radius = if self.join == LineJoin::Mitre {
            self.diameter.saturating_mul(5).saturating_add(1)
        } else if self.end == LineEnd::Square {
            self.diameter
        } else {
            self.diameter / 2 + 1
        };
        path.vertices[..path.len].iter().map(|p| Rect::new(
            p.x.saturating_sub(radius), p.y.saturating_sub(radius),
            p.x.saturating_add(radius), p.y.saturating_add(radius),
        )).reduce(Rect::enclosing).unwrap_or_default()
    }

    fn contains(self, path: &Path, p: Point) -> bool {
        self.diameter > 0 && path.figures().any(|(f, closed)| {
            figure_stroke(p, f, closed, self.diameter, self.end, self.join)
        })
    }
}

#[derive(Clone, Copy)]
enum ModelFigure {
    Empty,
    Point(Point),
    Line(Point, Point),
}

fn contour_continues_above(figure: &[Point], index: usize, forward: bool) -> bool {
    let y = figure[index].y;
    let (before, after) = figure.split_at(index);
    let next_row = if forward {
        after.iter().chain(before).find(|point| point.y != y)
    } else {
        before.iter().rev().chain(after.iter().rev()).find(|point| point.y != y)
    };
    next_row.is_some_and(|point| point.y > y)
}

fn outline_join_span(
    figure: &[Point], index: usize, previous: Point, next: Point,
) -> Option<(i32, i32)> {
    let upper = figure[index];
    let project = |lower: Point, inset: i64| {
        let dx = i64::from(lower.x) - i64::from(upper.x);
        let dy = i64::from(upper.y) - i64::from(lower.y);
        let reach = ((dx.abs().saturating_sub(1) / (2 * dy)) - inset).max(0);
        (i64::from(upper.x) + dx.signum() * reach) as i32
    };

    // At a cusp, use the strict half-row projection of both lower edges.
    if previous.y < upper.y && next.y < upper.y {
        let (a, b) = (project(previous, 0), project(next, 0));
        return Some((upper.x.min(a).min(b), upper.x.max(a).max(b)));
    }

    // On a continuing edge, leave the outermost projected pel outside the fill.
    let lower = if previous.y < upper.y && contour_continues_above(figure, index, true) {
        previous
    } else if next.y < upper.y && contour_continues_above(figure, index, false) {
        next
    } else {
        return None;
    };
    let end = project(lower, 1);
    (end != upper.x).then_some((end.min(upper.x), end.max(upper.x)))
}

pub(crate) struct Path {
    pub(crate) rounding_outline: bool,
    pub(crate) outline_samples: Option<usize>,
    bracket: Bracket,
    vertices: [Point; LIMIT],
    flags: [u8; LIMIT],
    len: usize,
    new_figure: bool,
    start_world: Point,
    model_bounds: Rect,
    model_fill_bounds: Rect,
    model_figure: ModelFigure,
    model_figure_bounds: Rect,
    model_figure_has_area: bool,
}

impl Path {
    pub(crate) const fn new() -> Self {
        Self {
            rounding_outline: false,
            outline_samples: None,
            bracket: Bracket::Empty,
            vertices: [ZERO; LIMIT],
            flags: [0; LIMIT],
            len: 0,
            new_figure: true,
            start_world: ZERO,
            model_bounds: EMPTY_BOUNDARY,
            model_fill_bounds: EMPTY_BOUNDARY,
            model_figure: ModelFigure::Empty,
            model_figure_bounds: EMPTY_BOUNDARY,
            model_figure_has_area: false,
        }
    }

    pub(crate) fn reset_bracket(&mut self, clear: bool) {
        self.bracket = match (clear, self.bracket) {
            (false, bracket @ Bracket::Widened(_)) => bracket,
            (false, Bracket::Ready | Bracket::Path) => Bracket::Ready,
            _ => Bracket::Empty,
        };
        if self.bracket == Bracket::Empty {
            self.clear_geometry();
        }
    }

    pub(crate) fn is_area(&self) -> bool {
        matches!(self.bracket, Bracket::Area(..))
    }

    pub(crate) fn capturing(&self) -> bool {
        matches!(self.bracket, Bracket::Path | Bracket::Area(..))
    }

    pub(crate) fn capturing_path(&self) -> bool {
        self.bracket == Bracket::Path
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.bracket == Bracket::Empty
    }

    pub(crate) fn move_to(&mut self) {
        self.model_fill_bounds = self.filled_bounds();
        self.new_figure = true;
        self.model_figure = ModelFigure::Empty;
        self.model_figure_bounds = EMPTY_BOUNDARY;
        self.model_figure_has_area = false;
    }

    fn clear_geometry(&mut self) {
        self.len = 0;
        self.move_to();
        self.model_bounds = EMPTY_BOUNDARY;
        self.model_fill_bounds = EMPTY_BOUNDARY;
    }

    fn filled_bounds(&self) -> Rect {
        if self.model_figure_has_area {
            self.model_fill_bounds.enclosing(self.model_figure_bounds)
        } else {
            self.model_fill_bounds
        }
    }

    pub(crate) fn include_model_geometry(&mut self, bounds: Rect, points: &[Point]) {
        self.model_bounds = self.model_bounds.enclosing(bounds);
        self.model_figure_bounds = self.model_figure_bounds.enclosing(bounds);
        for &p in points {
            self.model_figure = match self.model_figure {
                ModelFigure::Empty => ModelFigure::Point(p),
                ModelFigure::Point(a) if a != p => ModelFigure::Line(a, p),
                ModelFigure::Line(a, b) => {
                    let delta = |x, y| i128::from(x) - i128::from(y);
                    self.model_figure_has_area |= delta(b.x, a.x) * delta(p.y, a.y)
                        != delta(b.y, a.y) * delta(p.x, a.x);
                    ModelFigure::Line(a, b)
                }
                figure => figure,
            };
        }
    }

    pub(crate) fn check_line(&self) -> GpiResult<()> {
        if self.len + 1 + usize::from(self.new_figure) > LIMIT {
            return Err(GpiError::CAPACITY);
        }
        Ok(())
    }

    pub(crate) fn cursor(&self) -> (usize, bool, Point) {
        (self.len, self.new_figure, self.start_world)
    }

    pub(crate) fn restore_cursor(&mut self, (len, new_figure, start_world): (usize, bool, Point)) {
        self.len = len;
        self.new_figure = new_figure;
        self.start_world = start_world;
    }

    pub(crate) fn mark_outline_upper_row(&mut self) {
        self.flags[self.len - 1] = OUTLINE_UPPER_ROW;
    }

    pub(crate) fn line(&mut self, world: Point, from: Point, to: Point) -> GpiResult<()> {
        if self.outline_samples.is_some() && !self.new_figure {
            if from == to {
                return Ok(());
            }
            if self.len >= 2 && self.flags[self.len - 1] == 0
                && self.vertices[self.len - 1] == from
            {
                let previous = self.vertices[self.len - 2];
                let (dx, dy) = (i128::from(from.x) - i128::from(previous.x), i128::from(from.y) - i128::from(previous.y));
                let (ex, ey) = (i128::from(to.x) - i128::from(from.x), i128::from(to.y) - i128::from(from.y));
                if ex.abs().max(ey.abs()) == 1 && dx * ey == dy * ex && dx * ex + dy * ey > 0 {
                    self.vertices[self.len - 1] = to;
                    return Ok(());
                }
            }
        }
        self.check_line()?;
        if self.new_figure {
            self.start_world = world;
            self.vertices[self.len] = from;
            self.flags[self.len] = FIGURE_START;
            self.len += 1;
            self.new_figure = false;
        }
        self.vertices[self.len] = to;
        self.flags[self.len] = 0;
        self.len += 1;
        Ok(())
    }

    fn figures(&self) -> impl Iterator<Item = (&[Point], bool)> {
        let mut start = 0;
        core::iter::from_fn(move || {
            if start == self.len {
                return None;
            }
            let end = self.flags[start + 1..self.len]
                .iter()
                .position(|v| *v == FIGURE_START)
                .map_or(self.len, |n| start + 1 + n);
            let result = &self.vertices[start..end];
            start = end;
            Some((result, self.flags[end - 1] == FIGURE_END_CLOSED))
        })
    }

    fn character_spans(&self, y: i32, spans: &mut [(i32, i32); LIMIT]) -> usize {
        const SCALE: i64 = 1 << 16;
        const HALF: i64 = SCALE / 2;
        let mut crossings = [(0i32, 0i32); LIMIT];
        let (mut n, mut count) = (0, 0);
        let mut offset = 0;
        let refined = self.outline_samples.is_some();
        for (figure, _) in self.figures() {
            let flags = &self.flags[offset..offset + figure.len()];
            offset += figure.len();
            let edges = figure.iter().zip(figure.iter().cycle().skip(1));
            let mut previous = figure.iter().rfind(|&&point| point != figure[0]).copied();
            for (i, (&a, &b)) in edges.enumerate() {
                if a == b {
                    continue;
                }
                if a.y == y {
                    if let Some(prior) = previous {
                        let span = if refined {
                            outline_join_span(figure, i, prior, b)
                        } else {
                            (prior.y < y && b.y < y).then_some((a.x, a.x))
                        };
                        if let Some(span) = span {
                            // The lower edge ends here and has no half-open crossing.
                            spans[count] = span;
                            count += 1;
                        }
                    }
                }
                previous = Some(a);
                if a.y == b.y {
                    if a.y == y && a.x != b.x {
                        let j = (i + 1) % figure.len();
                        // At an ascending join the lower conic's first X on
                        // its last scanline is outside the interior span.
                        let trim_a = flags[i] == OUTLINE_UPPER_ROW
                            && contour_continues_above(figure, i, true);
                        let trim_b = flags[j] == OUTLINE_UPPER_ROW
                            && contour_continues_above(figure, j, false);
                        let (left, right) = if a.x < b.x {
                            (a.x + i32::from(trim_a), b.x - i32::from(trim_b))
                        } else {
                            (b.x + i32::from(trim_b), a.x - i32::from(trim_a))
                        };
                        if left <= right {
                            spans[count] = (left, right);
                            count += 1;
                        }
                    }
                    continue;
                }
                let (lo, hi) = if a.y < b.y { (a, b) } else { (b, a) };
                if (lo.y..hi.y).contains(&y) {
                    let delta = (i64::from(hi.x) - i64::from(lo.x)) * SCALE
                        / (i64::from(hi.y) - i64::from(lo.y));
                    let x = i64::from(lo.x) * SCALE + delta * (i64::from(y) - i64::from(lo.y));
                    // Evaluate a half-pel crossing on the side just below the scanline.
                    let bias = HALF - i64::from(hi.x > lo.x);
                    let current = ((x + bias) >> 16) as i32;
                    let next = if !refined {
                        current
                    } else if y + 1 == hi.y {
                        hi.x
                    } else {
                        ((x + delta + bias) >> 16) as i32
                    };
                    crossings[n] = (current, next);
                    n += 1;
                }
            }
        }
        crossings[..n].sort_unstable();
        for pair in crossings[..n].chunks_exact(2) {
            let (left, next_left) = pair[0];
            let (right, next_right) = pair[1];
            // A shallow edge can cross several pels before the next row.
            spans[count] = (
                left.min(next_left.saturating_add(1)),
                right.max(next_right.saturating_sub(1)),
            );
            count += 1;
        }
        spans[..count].sort_unstable();
        count
    }

    fn interior(&self, mode: FillMode) -> GpiResult<dcpu32_gdi::Region> {
        if self.len < 3 {
            return Ok(dcpu32_gdi::Region::EMPTY);
        }
        // Connect each closed contour to the first vertex and back. The two
        // identical bridge edges cancel for both winding and even/odd fills.
        let mut points = [dcpu32_gdi::Point::new(0, 0); 2 * LIMIT];
        let mut count = 0;
        for (figure, _) in self.figures() {
            for p in figure.iter().chain([&figure[0], &self.vertices[0]]) {
                points[count] = dcpu32_gdi::Point::new(p.x, p.y);
                count += 1;
            }
        }
        dcpu32_gdi::Region::polygon(&points[..count], mode).map_err(|_| GpiError::CAPACITY)
    }
}

// Distances use half-pel units. For even widths the centre lies between pels.
fn within_stroke(p: Point, a: Point, b: Point, width: i32, start: LineEnd, end: LineEnd) -> bool {
    let bias = i128::from(width % 2 == 0);
    let delta = |x: i32, y: i32| i128::from(x) - i128::from(y);
    let (x, y) = (2 * delta(p.x, a.x) + bias, 2 * delta(p.y, a.y) + bias);
    let (dx, dy) = (delta(b.x, a.x), delta(b.y, a.y));
    let length2 = dx * dx + dy * dy;
    let radius2 = i128::from(width) * i128::from(width);
    let projection = x * dx + y * dy;
    if length2 == 0 {
        return match start {
            LineEnd::Flat => false,
            LineEnd::Square => x.abs().max(y.abs()) <= i128::from(width),
            LineEnd::Round => x * x + y * y <= radius2,
        };
    }
    let limit = (radius2 * length2).isqrt();
    if (x * dy - y * dx).abs() > limit {
        return false;
    }
    let (cap, distance, x, y) = if projection < 0 {
        (start, -projection, x, y)
    } else if projection > 2 * length2 {
        (end, projection - 2 * length2, x - 2 * dx, y - 2 * dy)
    } else {
        return true;
    };
    match cap {
        LineEnd::Flat => false,
        LineEnd::Square => distance <= limit,
        LineEnd::Round => x * x + y * y <= radius2,
    }
}

// The missing wedge between two flat-ended strips is bounded by the outer
// normals. A bevel cuts it at their endpoints; a mitre extends both strip edges.
fn within_join(p: Point, a: Point, b: Point, c: Point, width: i32, join: LineJoin) -> bool {
    let delta = |x, y| i128::from(x) - i128::from(y);
    let (dx, dy) = (delta(b.x, a.x), delta(b.y, a.y));
    let (ex, ey) = (delta(c.x, b.x), delta(c.y, b.y));
    let turn = (dx * ey - dy * ex).signum();
    let bias = i128::from(width % 2 == 0);
    let (x, y) = (2 * delta(p.x, b.x) + bias, 2 * delta(p.y, b.y) + bias);
    let w = i128::from(width);
    if turn == 0 || x.abs().max(y.abs()) > 10 * w
        || dx * x + dy * y < 0 || ex * x + ey * y > 0
    {
        return false;
    }
    let ((ax, ay), (cx, cy), cosine, mitre) = join_planes((dx, dy), (ex, ey), turn, join);
    let first = ax * x + ay * y;
    let second = cx * x + cy * y;
    if mitre {
        first <= w * NORMAL_UNIT && second <= w * NORMAL_UNIT
    } else {
        (first + second) * NORMAL_UNIT <= w * (NORMAL_UNIT * NORMAL_UNIT + cosine)
    }
}

const NORMAL_UNIT: i128 = 1 << 20;
type Direction = (i128, i128);

fn join_planes(incoming: Direction, outgoing: Direction, turn: i128, join: LineJoin) -> (Direction, Direction, i128, bool) {
    let normal = |(dx, dy): Direction| {
        let length = ((dx * dx + dy * dy) * NORMAL_UNIT * NORMAL_UNIT).isqrt();
        (turn * dy * NORMAL_UNIT * NORMAL_UNIT / length, -turn * dx * NORMAL_UNIT * NORMAL_UNIT / length)
    };
    let first = normal(incoming);
    let second = normal(outgoing);
    let cosine = first.0 * second.0 + first.1 * second.1;
    // The full mitre length divided by width is sec(half the turn angle).
    let mitre = join == LineJoin::Mitre && 50 * (NORMAL_UNIT * NORMAL_UNIT + cosine) >= NORMAL_UNIT * NORMAL_UNIT;
    (first, second, cosine, mitre)
}

enum StrokePart {
    Edge(Point, Point, LineEnd, LineEnd),
    Join(Point, Point, Point),
}

fn figure_stroke(p: Point, figure: &[Point], closed: bool, width: i32, end: LineEnd, join: LineJoin) -> bool {
    visit_stroke(figure, closed, end, join, |part| match part {
        StrokePart::Edge(a, b, start, end) => within_stroke(p, a, b, width, start, end),
        StrokePart::Join(a, b, c) => within_join(p, a, b, c, width, join),
    })
}

fn visit_stroke(
    figure: &[Point], closed: bool, end: LineEnd, join: LineJoin,
    mut hit: impl FnMut(StrokePart) -> bool,
) -> bool {
    let mut edges = figure.windows(2).filter(|edge| edge[0] != edge[1]).peekable();
    let Some(first) = edges.peek().copied() else {
        return hit(StrokePart::Edge(figure[0], figure[0], end, end));
    };
    let inner = if join == LineJoin::Round { LineEnd::Round } else { LineEnd::Flat };
    let outer = if closed { inner } else { end };
    let mut start = outer;
    while let Some(edge) = edges.next() {
        let next = edges.peek().copied();
        let finish = if next.is_some() { inner } else { outer };
        if hit(StrokePart::Edge(edge[0], edge[1], start, finish)) {
            return true;
        }
        if join != LineJoin::Round {
            if let Some(after) = next.or_else(|| closed.then_some(first)) {
                if hit(StrokePart::Join(edge[0], edge[1], after[1])) {
                    return true;
                }
            }
        }
        start = inner;
    }
    false
}

/// Caller-owned storage for a selected device-space clip path. Saving a PS
/// keeps a reference to its selected paths; selecting another intersects them.
pub struct ClipPath<'a> {
    pub(crate) bounds: Rect,
    path: Path,
    mode: FillMode,
    previous: Option<&'a ClipPath<'a>>,
}

impl Default for ClipPath<'_> {
    fn default() -> Self {
        Self {
            bounds: Rect::default(),
            path: Path::new(),
            mode: FillMode::Alternate,
            previous: None,
        }
    }
}

impl ClipPath<'_> {
    pub(crate) fn contains(&self, point: Point) -> bool {
        if !self.bounds.contains(point) {
            return false;
        }
        let mut current = Some(self);
        while let Some(clip) = current {
            if !clip.includes(point) {
                return false;
            }
            current = clip.previous;
        }
        true
    }

    fn includes(&self, p: Point) -> bool {
        if let Bracket::Widened(stroke) = self.path.bracket {
            return stroke.contains(&self.path, p);
        }
        let mut winding = 0i32;
        for (figure, _) in self.path.figures() {
            let mut a = figure[figure.len() - 1];
            for &b in figure {
                let delta = |x: i32, y: i32| i128::from(x) - i128::from(y);
                let cross = delta(b.x, a.x) * delta(p.y, a.y) - delta(b.y, a.y) * delta(p.x, a.x);
                if cross == 0
                    && (a.x.min(b.x)..=a.x.max(b.x)).contains(&p.x)
                    && (a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y)
                {
                    return true;
                }
                if a.y <= p.y && p.y < b.y && cross > 0 {
                    winding += 1;
                }
                if b.y <= p.y && p.y < a.y && cross < 0 {
                    winding -= 1;
                }
                a = b;
            }
        }
        match self.mode {
            FillMode::Alternate => winding % 2 != 0,
            FillMode::Winding => winding != 0,
        }
    }
}

impl<'a> Gpi<'a> {
    /// Supply slots for clip paths selected during MET playback. A selected
    /// slot stays borrowed because a saved PS can still refer to it.
    pub fn provide_metafile_clip_storage(&mut self, storage: &'a mut [ClipPath<'a>]) {
        self.metafile_clip_storage = Some(storage);
    }

    pub(super) fn check_metafile_clip_storage(&mut self, count: usize) -> GpiResult<()> {
        if self.surface.metafile_recorder().is_none()
            && count > self.metafile_clip_storage.as_ref().map_or(0, |slots| slots.len())
        {
            return Err(GpiError::CAPACITY);
        }
        Ok(())
    }

    pub(super) fn select_metafile_clip_path(&mut self, mode: FillMode, visible: bool) -> GpiResult<()> {
        if !matches!(self.path.bracket, Bracket::Ready | Bracket::Widened(_)) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if self.surface.metafile_recorder().is_some() {
            return self.set_clip_path(1, mode, None);
        }
        let (slot, remaining) = self.metafile_clip_storage.take()
            .and_then(<[_]>::split_first_mut)
            .ok_or(GpiError::CAPACITY)?;
        self.metafile_clip_storage = Some(remaining);
        if !visible {
            self.path.clear_geometry();
        }
        self.set_clip_path(1, mode, Some(slot))
    }

    /// Select a completed path (id 1, SCP_AND) or release all clip paths
    /// (id 0, SCP_RESET). Selection consumes the path definition.
    pub fn set_clip_path(
        &mut self,
        id: i32,
        mode: FillMode,
        storage: Option<&'a mut ClipPath<'a>>,
    ) -> GpiResult<()> {
        if self.surface.metafile_recorder().is_some() {
            use crate::metafile::PathOrder;
            let order = match (id, storage) {
                (0, None) => PathOrder::ResetClip,
                (1, _) if matches!(self.path.bracket, Bracket::Ready | Bracket::Widened(_)) => {
                    PathOrder::Clip(mode)
                }
                _ => return Err(GpiError::INVALID_PARAMETER),
            };
            if let Some(recorder) = self.record_graphics()? {
                recorder.path(order)?;
            }
            if id == 1 {
                self.path.bracket = Bracket::Empty;
            } else {
                self.state.clip_path = None;
            }
            return Ok(());
        }
        match (id, storage) {
            (0, None) => self.state.clip_path = None,
            (1, Some(slot)) if matches!(self.path.bracket, Bracket::Ready | Bracket::Widened(_)) => {
                let bounds = if let Bracket::Widened(stroke) = self.path.bracket {
                    stroke.bounds(&self.path)
                } else {
                    self.path.vertices[..self.path.len]
                    .iter()
                    .map(|p| Rect::new(p.x, p.y, p.x.saturating_add(1), p.y.saturating_add(1)))
                    .reduce(Rect::enclosing)
                    .unwrap_or_default()
                };
                let bounds = self.state.clip_path.map_or(bounds, |clip| {
                    bounds.intersection(clip.bounds).unwrap_or_default()
                });
                *slot = ClipPath {
                    bounds,
                    path: core::mem::replace(&mut self.path, Path::new()),
                    mode,
                    previous: self.state.clip_path,
                };
                self.state.clip_path = Some(slot);
            }
            _ => return Err(GpiError::INVALID_PARAMETER),
        }
        Ok(())
    }
}

impl Gpi<'_> {
    fn start_bracket(&mut self, bracket: Bracket) -> GpiResult<()> {
        if self.path.capturing() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let next_generation = self.path_generation.checked_add(1).ok_or(GpiError::CAPACITY)?;
        if bracket == Bracket::Path {
            if let Some(recorder) = self.record_graphics()? {
                recorder.path(crate::metafile::PathOrder::Begin)?;
            }
        }
        self.path_generation = next_generation;
        self.path.bracket = bracket;
        self.path.clear_geometry();
        Ok(())
    }

    pub(super) fn capture_line(&mut self, from: Point, to: Point, world_end: Point) -> GpiResult<()> {
        let world_start = self.position();
        let start = self.state.model.convert(world_start)?;
        let end = self.state.model.convert(world_end)?;
        let points = [start, end];
        let points = if matches!(self.path.model_figure, ModelFigure::Empty) { &points[..] } else { &points[1..] };
        self.path.line(world_start, from, to)?;
        self.path.include_model_geometry(crate::point_bounds(points), points);
        Ok(())
    }

    pub fn begin_path(&mut self, id: i32) -> GpiResult<()> {
        if id != 1 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.start_bracket(Bracket::Path)
    }

    pub fn close_figure(&mut self) -> GpiResult<()> {
        crate::pmgre::gre_entry3(self, 0, crate::pmgre::CLOSE_FIGURE).map(|_| ())
    }

    pub(crate) fn close_current_figure(&mut self) -> GpiResult<()> {
        if self.path.bracket != Bracket::Path {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let closing = if self.path.new_figure {
            None
        } else {
            self.path.check_line()?;
            Some((self.to_device(self.position())?, self.to_device(self.path.start_world)?))
        };
        if let Some(recorder) = self.record_graphics()? {
            recorder.path(crate::metafile::PathOrder::Close)?;
        }
        if let Some((from, end)) = closing {
            self.capture_line(from, end, self.path.start_world)?;
            self.state.position = self.path.start_world;
            self.path.flags[self.path.len - 1] = FIGURE_END_CLOSED;
        }
        self.path.move_to();
        Ok(())
    }

    pub fn end_path(&mut self) -> GpiResult<()> {
        if self.path.bracket != Bracket::Path {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if let Some(recorder) = self.record_graphics()? {
            recorder.path(crate::metafile::PathOrder::End)?;
        }
        self.path.bracket = Bracket::Ready;
        Ok(())
    }

    pub fn fill_path(&mut self, id: i32, mode: FillMode) -> GpiResult<()> {
        if id != 1 || !matches!(self.path.bracket, Bracket::Ready | Bracket::Widened(_)) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if let Some(recorder) = self.record_graphics()? {
            recorder.path(crate::metafile::PathOrder::Fill(mode))?;
            self.path.bracket = Bracket::Empty;
            return Ok(());
        }
        match self.path.bracket {
            Bracket::Widened(stroke) => self.paint_stroke(stroke, None)?,
            Bracket::Ready => {
                self.paint_path_interior(mode)?;
                self.include_path_output_bounds(self.path.model_bounds)?;
            }
            _ => return Err(GpiError::INVALID_PARAMETER),
        }
        self.path.bracket = Bracket::Empty;
        Ok(())
    }

    pub(super) fn paint_device_text_rectangle(
        &mut self, rect: Rect, color: crate::Rgb, mix: crate::MixMode, halftone: bool,
    ) {
        if mix == crate::MixMode::Leave { return; }
        let Some(bounds) = rect.intersection(self.drawable_bounds()) else { return; };
        let path = vector_fill::VectorPath::from_rects(core::iter::once(bounds), bounds);
        vector_fill::rasterize(&path, bounds, FillMode::Winding, None, |x, y| {
            if !halftone || (x ^ y) & 1 != 0 {
                self.plot_mix(Point::new(x, y), color, mix);
            }
        });
    }

    /// Rasterize a sampled image with disjoint foreground and background coverage.
    pub(super) fn paint_bitmap_coverage(
        &mut self, rect: Rect, colors: [(crate::Rgb, crate::MixMode); 2],
        mut sample: impl FnMut(Point) -> Option<bool>,
    ) {
        self.paint_bitmap_mask(rect, colors, |tile, spans| {
            for y in tile.bottom..tile.top {
                let mut run = None;
                let mut left = tile.left;
                for x in tile.left..tile.right {
                    let pel = sample(Point::new(x, y)).map(usize::from)
                        .filter(|&kind| colors[kind].1 != crate::MixMode::Leave);
                    if pel == run { continue; }
                    if let Some(kind) = run {
                        spans[kind].push(vello_cpu::kurbo::Rect::new(
                            f64::from(left), f64::from(y), f64::from(x), f64::from(y + 1),
                        ));
                    }
                    run = pel;
                    left = x;
                }
                if let Some(kind) = run {
                    spans[kind].push(vello_cpu::kurbo::Rect::new(
                        f64::from(left), f64::from(y), f64::from(tile.right), f64::from(y + 1),
                    ));
                }
            }
        });
    }

    pub(super) fn paint_bitmap_rectangles(
        &mut self, rect: Rect, colors: [(crate::Rgb, crate::MixMode); 2], rectangles: &[alloc::vec::Vec<Rect>; 2],
    ) {
        self.paint_bitmap_mask(rect, colors, |tile, spans| {
            for (kind, rectangles) in rectangles.iter().enumerate() {
                if colors[kind].1 == crate::MixMode::Leave { continue; }
                spans[kind].extend(rectangles.iter().filter_map(|&bounds| tile.intersection(bounds)).map(|bounds| {
                    vello_cpu::kurbo::Rect::new(f64::from(bounds.left), f64::from(bounds.bottom),
                        f64::from(bounds.right), f64::from(bounds.top))
                }));
            }
        });
    }

    fn paint_bitmap_mask(
        &mut self, rect: Rect, colors: [(crate::Rgb, crate::MixMode); 2],
        mut collect: impl FnMut(Rect, &mut [alloc::vec::Vec<vello_cpu::kurbo::Rect>; 2]),
    ) {
        let Some(bounds) = rect.intersection(self.drawable_bounds()) else { return; };
        let mut coverage = crate::coverage::Coverage::new();
        let mut spans = [alloc::vec::Vec::new(), alloc::vec::Vec::new()];
        for tile in vector_fill::coverage_tiles(bounds) {
            collect(tile, &mut spans);
            let [paper, ink] = &mut spans;
            if paper.is_empty() && ink.is_empty() { continue; }
            let width = tile.width() as u16;
            let image = coverage.render_bitmap_mask(
                ink.drain(..), paper.drain(..), [tile.left, tile.bottom], [width, tile.height() as u16],
            );
            for (dy, row) in image.data().chunks_exact(usize::from(width)).enumerate() {
                for (dx, pixel) in row.iter().enumerate() {
                    if pixel.a == 0 { continue; }
                    let (color, mix) = colors[usize::from(pixel.r != 0)];
                    self.plot_mix(Point::new(tile.left + dx as i32, tile.bottom + dy as i32), color, mix);
                }
            }
        }
    }

    pub(super) fn paint_transformed_text_rectangle(
        &mut self, world: Rect, extent: Rect, color: crate::Rgb, mix: crate::MixMode, halftone: bool,
    ) -> GpiResult<()> {
        use crate::transform::Space;

        let Some(bounds) = extent.intersection(self.drawable_bounds()) else { return Ok(()); };
        let mut coverage = crate::coverage::Coverage::new();
        let mut spans = alloc::vec::Vec::new();
        for band in vector_fill::coverage_bands(bounds) {
            let result = (|| {
                for y in band.bottom..band.top {
                    let mut start = None;
                    for x in band.left..band.right {
                        if halftone && (x ^ y) & 1 == 0 { continue; }
                        let point = self.convert_point(Space::Device, Space::World, Point::new(x, y));
                        if point.is_ok_and(|point| world.contains(point)) {
                            start.get_or_insert(x);
                        } else if let Some(left) = start.take() {
                            spans.push(Rect::new(left, y, x, y + 1));
                        }
                        point?;
                    }
                    if let Some(left) = start {
                        spans.push(Rect::new(left, y, band.right, y + 1));
                    }
                }
                Ok::<(), GpiError>(())
            })();
            if !spans.is_empty() {
                let path = vector_fill::VectorPath::from_rects(spans.drain(..), band);
                // If conversion failed, the collected intervals are the same
                // pixels the row-major GPI sampler would already have painted.
                vector_fill::try_rasterize_candidates(&mut coverage, &path, band, FillMode::Winding, false, |p, _| {
                    if !halftone || (p.x ^ p.y) & 1 != 0 {
                        self.plot_mix(p, color, mix);
                    }
                    Ok::<(), GpiError>(())
                })?;
            }
            result?;
        }
        Ok(())
    }

    pub(super) fn paint_outline_background(&mut self, corners: [Point; 4], color: crate::Rgb) {
        let extent = crate::point_bounds(&corners);
        let extent = Rect::new(extent.left, extent.bottom, extent.right.saturating_add(1), extent.top.saturating_add(1));
        let Some(bounds) = extent.intersection(self.drawable_bounds()) else { return; };
        let side = |a: Point, b: Point, p: Point| {
            let delta = |x, y| i128::from(x) - i128::from(y);
            delta(b.x, a.x) * delta(p.y, a.y) - delta(b.y, a.y) * delta(p.x, a.x)
        };
        let direction = side(corners[0], corners[1], corners[3]).signum();
        if direction == 0 {
            return;
        }
        let mut paint = |point: Point, edge: bool| {
            if !edge || (0..4).all(|i| direction * side(corners[i], corners[(i + 1) % 4], point) >= 0) {
                self.plot_background(point, color);
            }
        };
        if let Some(vector) = vector_fill::prepare_character_background(&corners) {
            vector_fill::rasterize_candidates(&vector, bounds, FillMode::Winding, true, paint);
        } else {
            for tile in vector_fill::coverage_tiles(bounds) {
                let vector = vector_fill::clip_character_background(&corners, tile);
                vector_fill::rasterize_candidates(&vector, tile, FillMode::Winding, true, &mut paint);
            }
        }
    }

    pub(super) fn paint_character_path(
        &mut self, coverage: &mut crate::coverage::Coverage, color: crate::Rgb, mix: crate::MixMode,
        clip: Option<Rect>, halftone: bool,
    ) -> GpiResult<()> {
        if self.path.len < 3 || mix == crate::MixMode::Leave {
            return Ok(());
        }
        let vertices = &self.path.vertices[..self.path.len];
        let extent = crate::point_bounds(vertices);
        let extent = Rect::new(extent.left, extent.bottom, extent.right.saturating_add(1), extent.top.saturating_add(1));
        if let Some(bounds) = extent.intersection(self.drawable_bounds()) {
            let paint = |ps: &mut Self, point: Point| {
                if halftone && (point.x ^ point.y) & 1 == 0 { return Ok(()); }
                if let Some(clip) = clip {
                    use crate::transform::Space;
                    let mut world = [point];
                    ps.convert(Space::Device, Space::World, &mut world)?;
                    if !clip.contains(world[0]) { return Ok(()); }
                }
                ps.plot_mix(point, color, mix);
                Ok::<(), GpiError>(())
            };
            if let Some(vector) = vector_fill::prepare_character(&self.path) {
                let mut row = None;
                let mut spans = [(0, 0); LIMIT];
                let mut len = 0;
                vector_fill::try_rasterize_candidates(coverage, &vector, bounds, FillMode::Alternate, true, |point, edge| {
                    if edge {
                        if row != Some(point.y) {
                            len = self.path.character_spans(point.y, &mut spans);
                            row = Some(point.y);
                        }
                        if !spans[..len].iter().any(|&(left, right)| (left..=right).contains(&point.x)) {
                            return Ok(());
                        }
                    }
                    paint(self, point)
                })?;
            } else {
                // Large coordinates enter Vello as a clipped union of the
                // exact glyph spans, bounded to one tile at a time.
                for tile in vector_fill::coverage_tiles(bounds) {
                    let rectangles = (tile.bottom..tile.top).flat_map(|y| {
                        let mut spans = [(0, 0); LIMIT];
                        let len = self.path.character_spans(y, &mut spans);
                        spans.into_iter().take(len).map(move |(left, right)| {
                            Rect::new(left, y, right.saturating_add(1), y + 1)
                        })
                    });
                    let vector = vector_fill::VectorPath::from_rects(rectangles, tile);
                    vector_fill::try_rasterize_candidates(coverage, &vector, tile, FillMode::Winding, false,
                        |point, _| paint(self, point))?;
                }
            }
        }
        self.include_path_output_bounds(self.path.filled_bounds())?;
        Ok(())
    }

    pub fn set_line_width_geom(&mut self, width: i32) -> GpiResult<()> {
        self.set_line_attribute(crate::LineAttribute::GeometricWidth(width))
    }

    pub fn line_width_geom(&self) -> i32 {
        self.state.geometric_width
    }

    pub fn set_line_end(&mut self, value: i32) -> GpiResult<()> {
        self.set_line_attribute(crate::LineAttribute::End(value))
    }

    pub fn line_end(&self) -> i32 {
        self.state.line_end as i32
    }

    pub fn modify_path(&mut self, id: i32, mode: i32) -> GpiResult<()> {
        crate::pmgre::gre_entry5_modify_path(self, id, mode, 0, crate::pmgre::MODIFY_PATH)
            .map(|_| ())
    }

    pub(crate) fn widen_path(&mut self, id: i32, mode: i32) -> GpiResult<()> {
        if id != 1 || mode != MPATH_STROKE {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let (stroke, outline) = self.prepare_stroke()?;
        if let Some(recorder) = self.record_graphics()? {
            recorder.path(crate::metafile::PathOrder::Widen)?;
        }
        if let Some(outline) = outline {
            self.path = outline;
        }
        self.path.bracket = Bracket::Widened(stroke);
        Ok(())
    }

    fn prepare_stroke(&self) -> GpiResult<(Stroke, Option<Path>)> {
        let outline = match self.path.bracket {
            Bracket::Ready => None,
            Bracket::Widened(stroke) => Some(stroke_outline::trace(&self.path, stroke)?),
            _ => return Err(GpiError::INVALID_PARAMETER),
        };
        let len = outline.as_ref().map_or(self.path.len, |path| path.len);
        Ok((self.current_stroke(len)?, outline))
    }

    fn current_stroke(&self, len: usize) -> GpiResult<Stroke> {
        let width = self.line_width_geom();
        let diameter = if width == 0 || len == 0 {
            0
        } else {
            let origin = self.to_device(ZERO)?;
            let axis = |p| -> GpiResult<(i128, i128)> {
                let p = self.to_device(p)?;
                Ok((
                    i128::from(p.x) - i128::from(origin.x),
                    i128::from(p.y) - i128::from(origin.y),
                ))
            };
            let (ax, ay) = axis(Point::new(width, 0))?;
            let (bx, by) = axis(Point::new(0, width))?;
            let squared = ax * ax + ay * ay;
            if ax * bx + ay * by != 0 || squared != bx * bx + by * by {
                return Err(GpiError::UNSUPPORTED);
            }
            i32::try_from(squared.isqrt()).map_err(|_| GpiError::INVALID_PARAMETER)?
        };
        Ok(Stroke { diameter, end: self.state.line_end, join: self.state.line_join })
    }

    fn paint_stroke(&mut self, stroke: Stroke, outline: Option<&Path>) -> GpiResult<()> {
        let path = outline.unwrap_or(&self.path);
        let bounds = stroke.bounds(path);
        if let Some(bounds) = bounds.intersection(self.drawable_bounds()) {
            let pattern = self.fill_pattern()?;
            let (ink, background) = self.paint_colors()?;
            // Even on a very large memory PS, bound the coordinates Vello
            // sees after it translates the clip to each local tile.
            const BAND: i32 = 32_752;
            for y in (bounds.bottom..bounds.top).step_by(BAND as usize) {
                for x in (bounds.left..bounds.right).step_by(BAND as usize) {
                    let band = Rect::new(x, y, x.saturating_add(BAND).min(bounds.right),
                        y.saturating_add(BAND).min(bounds.top));
                    let path = outline.unwrap_or(&self.path);
                    if let Some(coverage) = vector_fill::prepare_axis_stroke(path, stroke, band) {
                        vector_fill::rasterize(&coverage, band, FillMode::Winding, None, |x, y| {
                            self.paint_pattern_pel(&pattern, ink, background, Point::new(x, y));
                        });
                    } else {
                        let coverage = vector_fill::prepare_stroke(path, stroke, band);
                        vector_fill::rasterize_candidates(&coverage, band, FillMode::Winding, true, |point, edge| {
                            if !edge || stroke.contains(outline.unwrap_or(&self.path), point) {
                                self.paint_pattern_pel(&pattern, ink, background, point);
                            }
                        });
                    }
                }
            }
        }
        if self.measure_boundaries() {
            if let Some(bounds) = stroke_bounds::model_bounds(self, outline.unwrap_or(&self.path), stroke) {
                self.include_model_bounds(bounds)?;
            }
        }
        Ok(())
    }

    pub fn stroke_path(&mut self, id: i32, options: u32) -> GpiResult<()> {
        if id != 1 || options != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let (stroke, outline) = self.prepare_stroke()?;
        if let Some(recorder) = self.record_graphics()? {
            recorder.path(crate::metafile::PathOrder::Stroke)?;
        } else {
            self.paint_stroke(stroke, outline.as_ref())?;
        }
        self.path.bracket = Bracket::Empty;
        Ok(())
    }

    pub fn begin_area(&mut self, mode: FillMode, boundary: bool) -> GpiResult<()> {
        self.start_bracket(Bracket::Area(mode, boundary))
    }

    pub fn end_area(&mut self) -> GpiResult<()> {
        let Bracket::Area(mode, boundary) = self.path.bracket else {
            return Err(GpiError::INVALID_PARAMETER);
        };
        self.paint_path_interior(mode)?;
        if boundary {
            let mut coverage = None;
            let mut start = 0;
            for i in 0..self.path.len {
                if self.path.flags[i] == FIGURE_START {
                    start = i;
                }
                let next = if i + 1 == self.path.len || self.path.flags[i + 1] == FIGURE_START {
                    start
                } else {
                    i + 1
                };
                self.device_line(&mut coverage, self.path.vertices[i], self.path.vertices[next])?;
            }
        }
        self.include_path_output_bounds(self.path.model_bounds)?;
        if !self.path.new_figure {
            self.state.position = self.path.start_world;
        }
        self.path.bracket = Bracket::Empty;
        Ok(())
    }

    fn include_path_output_bounds(&mut self, bounds: Rect) -> GpiResult<()> {
        if self.measure_boundaries() {
            self.include_model_bounds(bounds)?;
        }
        Ok(())
    }

    pub fn paint_region(&mut self, region: &crate::region::Region) -> GpiResult<()> {
        let pattern = self.fill_pattern()?;
        let (ink, background) = self.paint_colors()?;
        if let Some(bounds) = self.drawable_bounds().intersection(region.bounds()) {
            let path = vector_fill::VectorPath::from_rects(region.rectangles(), bounds);
            vector_fill::rasterize(&path, bounds, FillMode::Winding, None, |x, y| {
                self.paint_pattern_pel(&pattern, ink, background, Point::new(x, y));
            });
        }
        Ok(())
    }

    fn paint_path_interior(&mut self, mode: FillMode) -> GpiResult<()> {
        let path = vector_fill::prepare(&self.path);
        let region = path.as_ref().is_none_or(vector_fill::VectorPath::needs_region)
            .then(|| self.path.interior(mode)).transpose()?;
        let extent = crate::point_bounds(&self.path.vertices[..self.path.len]);
        self.paint_vector_interior(path, region.as_ref(), extent, mode)
    }

    pub(crate) fn paint_device_polygon<const N: usize>(
        &mut self, vertices: &[Point; N], mode: FillMode,
    ) -> GpiResult<()> {
        if let [a, b, c, d] = vertices.as_slice() {
            if (a.x == b.x && b.y == c.y && c.x == d.x && d.y == a.y)
                || (a.y == b.y && b.x == c.x && c.y == d.y && d.x == a.x)
            {
                let extent = crate::point_bounds(vertices);
                let path = vector_fill::VectorPath::from_rects(core::iter::once(extent), extent);
                return self.paint_vector_interior(Some(path), None, extent, mode);
            }
        }
        let path = vector_fill::prepare_polygon(vertices);
        let region = if path.as_ref().is_none_or(vector_fill::VectorPath::needs_region) {
            let points = vertices.map(|p| dcpu32_gdi::Point::new(p.x, p.y));
            Some(dcpu32_gdi::Region::polygon(&points, mode).map_err(|_| GpiError::CAPACITY)?)
        } else {
            None
        };
        self.paint_vector_interior(path, region.as_ref(), crate::point_bounds(vertices), mode)
    }

    fn paint_vector_interior(
        &mut self, path: Option<vector_fill::VectorPath>, region: Option<&dcpu32_gdi::Region>,
        extent: Rect, mode: FillMode,
    ) -> GpiResult<()> {
        let pattern = self.fill_pattern()?;
        let (ink, background) = self.paint_colors()?;
        let Some(bounds) = self.drawable_bounds().intersection(extent) else { return Ok(()); };
        let path = path.unwrap_or_else(|| {
            let rects = region.unwrap().rectangles().iter().copied().map(Rect::from);
            vector_fill::VectorPath::from_rects(rects, bounds)
        });
        let edge_rule = region.filter(|_| path.needs_edge_rule());
        vector_fill::rasterize(&path, bounds, mode, edge_rule, |x, y| {
            self.paint_pattern_pel(&pattern, ink, background, Point::new(x, y));
        });
        Ok(())
    }

    fn paint_pattern_pel(&mut self, pattern: &crate::pattern::FillPattern, ink: crate::Rgb, background: crate::Rgb, p: Point) {
        if let Some(color) = pattern.sample(p, ink) {
            self.plot(p, color);
        } else {
            if self.direct_pick.is_some() && self.device_visible(p) {
                self.note_pick(p);
            }
            self.plot_background(p, background);
        }
    }

    pub(crate) fn capture_box(&mut self, corners: &[Point], model: &[Point], style: BoxStyle) -> GpiResult<()> {
        if style != BoxStyle::Frame {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if self.path.len + corners.len() + 1 > LIMIT {
            return Err(GpiError::CAPACITY);
        }
        self.path.move_to();
        for (index, &from) in corners.iter().enumerate() {
            self.path.line(self.position(), from, corners[(index + 1) % corners.len()])?;
        }
        self.path.flags[self.path.len - 1] = FIGURE_END_CLOSED;
        self.path.include_model_geometry(crate::point_bounds(model), model);
        self.path.move_to();
        Ok(())
    }
}
