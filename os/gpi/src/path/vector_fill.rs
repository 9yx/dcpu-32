use alloc::vec::Vec;
use vello_cpu::{
    kurbo::{self, BezPath, Cap, Circle, ParamCurve, PathEl, PathSeg, Point as VelloPoint, Rect as VelloRect, Shape, Vec2},
    peniko::Fill,
};

use super::{join_planes, visit_stroke, FillMode, LineEnd, LineJoin, Path, Point, Rect, Stroke, StrokePart, NORMAL_UNIT};
use crate::coverage::Coverage;

const TILE_WIDTH: u16 = 128;
const TILE_HEIGHT: u16 = 32;

pub(super) struct VectorPath {
    geometry: Geometry,
    edges: Vec<[Point; 2]>,
    validate_region: bool,
}

enum Geometry {
    Outline(BezPath),
    Rectangles(Vec<Rect>),
}

impl VectorPath {
    pub(super) fn needs_edge_rule(&self) -> bool {
        !self.edges.is_empty()
    }

    pub(super) fn needs_region(&self) -> bool {
        self.validate_region || self.needs_edge_rule()
    }

    /// Convert already discretized geometry when the coordinates exceed the
    /// precision of Vello's subpel path pipeline.
    pub(super) fn from_rects(rects: impl Iterator<Item = Rect>, bounds: Rect) -> Self {
        let geometry = Geometry::Rectangles(rects.filter_map(|rect| bounds.intersection(rect)).collect());
        Self { geometry, edges: Vec::new(), validate_region: false }
    }
}

pub(super) fn prepare(path: &Path) -> Option<VectorPath> {
    prepare_figures(&path.vertices[..path.len], || path.figures().map(|(figure, _)| figure), false)
}

pub(super) fn prepare_character(path: &Path) -> Option<VectorPath> {
    prepare_figures(&path.vertices[..path.len], || path.figures().map(|(figure, _)| figure), true)
}

pub(super) fn prepare_polygon(vertices: &[Point]) -> Option<VectorPath> {
    prepare_figures(vertices, || core::iter::once(vertices), false)
}

pub(super) fn prepare_character_background(vertices: &[Point]) -> Option<VectorPath> {
    prepare_figures(vertices, || core::iter::once(vertices), true)
}

pub(super) fn clip_character_background(vertices: &[Point; 4], bounds: Rect) -> VectorPath {
    let mut polygon = BezPath::new();
    let point = |p: Point| VelloPoint::new(f64::from(p.x) + 0.5, f64::from(p.y) + 0.5);
    polygon.move_to(point(vertices[0]));
    for &vertex in &vertices[1..] {
        polygon.line_to(point(vertex));
    }
    polygon.close_path();
    let clip = VelloRect::new(f64::from(bounds.left), f64::from(bounds.bottom),
        f64::from(bounds.right), f64::from(bounds.top)).inflate(4.0, 4.0);
    let mut geometry = BezPath::new();
    append_clipped(&mut geometry, &polygon, clip);
    vector_with_edges(geometry)
}

pub(super) fn prepare_axis_stroke(path: &Path, stroke: Stroke, bounds: Rect) -> Option<VectorPath> {
    if stroke.diameter == 0 {
        return None;
    }
    let mut rectangles = Vec::new();
    let radius = stroke.diameter / 2;
    let odd = stroke.diameter % 2;
    let extension = |cap| if cap == LineEnd::Square { radius } else { 0 };
    // GPI samples half a pel later for an even width and includes both
    // endpoints for an odd width. Convert the inclusive high end once.
    let span = |a: i32, b: i32, low: i32, high: i32| {
        (a.saturating_sub(low), b.saturating_add(high + odd))
    };
    let along = |a, b, start, end| {
        if a <= b { span(a, b, extension(start), extension(end)) }
        else { span(b, a, extension(end), extension(start)) }
    };
    let half = |coordinate, direction| {
        if direction > 0 { span(coordinate, coordinate, 0, radius) }
        else { span(coordinate, coordinate, radius, 0) }
    };
    let axis = |a: i32, b: i32| (i64::from(b) - i64::from(a)).signum() as i32;
    for (figure, closed) in path.figures() {
        let unsupported = visit_stroke(figure, closed, stroke.end, stroke.join, |part| {
            let ((left, right), (bottom, top)) = match part {
                StrokePart::Edge(a, b, start, end) => {
                    if start == LineEnd::Round || end == LineEnd::Round || (a.x != b.x && a.y != b.y) {
                        return true;
                    }
                    if a == b {
                        if start == LineEnd::Flat { return false; }
                        (span(a.x, a.x, radius, radius), span(a.y, a.y, radius, radius))
                    } else if a.y == b.y {
                        (along(a.x, b.x, start, end), span(a.y, a.y, radius, radius))
                    } else {
                        (span(a.x, a.x, radius, radius), along(a.y, b.y, start, end))
                    }
                }
                StrokePart::Join(a, b, c) => {
                    let (dx, dy) = (axis(a.x, b.x), axis(a.y, b.y));
                    let (ex, ey) = (axis(b.x, c.x), axis(b.y, c.y));
                    if dx * ey == dy * ex {
                        return false;
                    }
                    if stroke.join != LineJoin::Mitre {
                        return true;
                    }
                    // The miter at an axis-aligned right angle fills the
                    // outside quadrant shared by the two flat-ended strips.
                    (half(b.x, dx - ex), half(b.y, dy - ey))
                }
            };
            rectangles.push(Rect::new(left, bottom, right, top));
            false
        });
        if unsupported {
            return None;
        }
    }
    Some(VectorPath::from_rects(rectangles.into_iter(), bounds))
}

pub(super) fn prepare_stroke(path: &Path, stroke: Stroke, bounds: Rect) -> VectorPath {
    let clip = (!within_subpixels(stroke.bounds(path))).then(|| {
        VelloRect::new(f64::from(bounds.left), f64::from(bounds.bottom),
            f64::from(bounds.right), f64::from(bounds.top)).inflate(4.0, 4.0)
    });
    let mut geometry = BezPath::new();
    let width = f64::from(stroke.diameter);
    let radius = width / 2.0;
    // Vello samples at half-pel centres. GPI samples integer coordinates
    // for odd widths and half-pel coordinates for even widths.
    let offset = f64::from(stroke.diameter % 2) * 0.5;
    let point = |p: Point| VelloPoint::new(f64::from(p.x) + offset, f64::from(p.y) + offset);
    let cap = |end| match end {
        LineEnd::Flat => Cap::Butt,
        LineEnd::Square => Cap::Square,
        LineEnd::Round => Cap::Round,
    };
    for (figure, closed) in path.figures() {
        visit_stroke(figure, closed, stroke.end, stroke.join, |part| {
            match part {
                StrokePart::Edge(a, b, start, end) if a != b => {
                    let mut style = kurbo::Stroke::new(width);
                    style.start_cap = cap(start);
                    style.end_cap = cap(end);
                    let center = [PathEl::MoveTo(point(a)), PathEl::LineTo(point(b))];
                    // Kurbo builds cap arcs in unit coordinates before scaling.
                    let tolerance = 0.125 / radius.max(1.0);
                    let shape = kurbo::stroke(center, &style, &kurbo::StrokeOpts::default(), tolerance);
                    append_positive(&mut geometry, shape, clip);
                }
                StrokePart::Edge(a, _, start, _) => {
                    let p = point(a);
                    let shape = match start {
                        LineEnd::Flat => BezPath::new(),
                        LineEnd::Square => VelloRect::from_center_size(p, (width, width)).to_path(0.125),
                        LineEnd::Round => Circle::new(p, radius).to_path(0.125),
                    };
                    append_positive(&mut geometry, shape, clip);
                }
                StrokePart::Join(a, b, c) => {
                    let shape = join_shape(a, b, c, point(b), width, stroke.join);
                    append_positive(&mut geometry, shape, clip);
                }
            }
            false
        });
    }

    vector_with_edges(geometry)
}

fn vector_with_edges(geometry: BezPath) -> VectorPath {
    let mut edges = Vec::new();
    let (mut current, mut start) = (Point::default(), Point::default());
    let edge_point = |p: VelloPoint| Point::new(p.x as i32, p.y as i32);
    kurbo::flatten(geometry.iter(), 0.125, |element| match element {
        PathEl::MoveTo(p) => { start = edge_point(p); current = start; }
        PathEl::LineTo(p) => {
            let next = edge_point(p);
            edges.push([current, next]);
            current = next;
        }
        PathEl::ClosePath => edges.push([current, start]),
        _ => unreachable!("flatten only emits lines"),
    });
    VectorPath { geometry: Geometry::Outline(geometry), edges, validate_region: false }
}

fn append_positive(geometry: &mut BezPath, shape: BezPath, clip: Option<VelloRect>) {
    if let Some(clip) = clip {
        append_clipped(geometry, &shape, clip);
        return;
    }
    let shape = if shape.area() < 0.0 { shape.reverse_subpaths() } else { shape };
    geometry.extend(shape.elements().iter().copied());
}

fn append_clipped(geometry: &mut BezPath, shape: &BezPath, clip: VelloRect) {
    let mut segments = shape.segments();
    let Some(first) = segments.next() else { return; };
    // Each strip, cap, or join is one convex piece. Clip before converting
    // coordinates to Vello's subpel representation, with room for edge ties.
    let origin = clip.origin();
    let mut points = Vec::from([first.start() - origin]);
    for segment in core::iter::once(first).chain(segments) {
        append_visible_segment(&mut points, segment, clip);
    }
    clip_half_plane(&mut points, Vec2::new(-1.0, 0.0), 0.0);
    clip_half_plane(&mut points, Vec2::new(1.0, 0.0), clip.width());
    clip_half_plane(&mut points, Vec2::new(0.0, -1.0), 0.0);
    clip_half_plane(&mut points, Vec2::new(0.0, 1.0), clip.height());
    // Near-coincident arc points at large radii can straddle a Vello
    // subpixel boundary after conversion. Snap before handing over the path.
    // GPI still resolves ties in the resulting narrow boundary band.
    let snap = |value: f64| ((value * 256.0 + 0.5) as i64) as f64 / 256.0;
    for p in &mut points {
        *p = Vec2::new(snap(p.x), snap(p.y));
    }
    points.dedup();
    let area: f64 = points.iter().zip(points.iter().cycle().skip(1)).map(|(&a, &b)| a.cross(b)).sum();
    if area < 0.0 {
        points.reverse();
    }
    if area != 0.0 {
        geometry.move_to(origin + points[0]);
        for &p in &points[1..] {
            geometry.line_to(origin + p);
        }
        geometry.close_path();
    }
}

fn append_visible_segment(points: &mut Vec<Vec2>, segment: PathSeg, clip: VelloRect) {
    let origin = clip.origin();
    let endpoints = VelloRect::from_points(segment.start(), segment.end());
    let control = match segment {
        PathSeg::Line(line) => {
            points.push(line.p1 - origin);
            return;
        }
        PathSeg::Quad(quad) => endpoints.union_pt(quad.p1),
        PathSeg::Cubic(cubic) => endpoints.union_pt(cubic.p1).union_pt(cubic.p2),
    };
    if control.x1 < clip.x0 || control.x0 > clip.x1 || control.y1 < clip.y0 || control.y0 > clip.y1 {
        // The chord and the entire curve lie outside the same clip plane.
        points.push(segment.end() - origin);
    } else if control.width().max(control.height()) <= 128.0 {
        kurbo::flatten([PathEl::MoveTo(segment.start()), segment.as_path_el()], 0.125, |element| {
            if let PathEl::LineTo(p) = element {
                points.push(p - origin);
            }
        });
    } else {
        let (first, last) = segment.subdivide();
        append_visible_segment(points, first, clip);
        append_visible_segment(points, last, clip);
    }
}

fn join_shape(a: Point, b: Point, c: Point, origin: VelloPoint, width: f64, join: LineJoin) -> BezPath {
    let delta = |p: Point, q: Point| (i128::from(p.x) - i128::from(q.x), i128::from(p.y) - i128::from(q.y));
    let (incoming, outgoing) = (delta(b, a), delta(c, b));
    let turn = (incoming.0 * outgoing.1 - incoming.1 * outgoing.0).signum();
    if turn == 0 {
        return BezPath::new();
    }
    let (first, second, cosine, miter) = join_planes(incoming, outgoing, turn, join);
    let direction = |(x, y)| Vec2::new(x as f64, y as f64);
    let radius = width / 2.0;
    let limit = 5.0 * width;
    let mut points = Vec::from([
        Vec2::new(-limit, -limit), Vec2::new(limit, -limit),
        Vec2::new(limit, limit), Vec2::new(-limit, limit),
    ]);
    clip_half_plane(&mut points, -direction(incoming), 0.0);
    clip_half_plane(&mut points, direction(outgoing), 0.0);
    let (first, second) = (direction(first), direction(second));
    if miter {
        clip_half_plane(&mut points, first, radius * NORMAL_UNIT as f64);
        clip_half_plane(&mut points, second, radius * NORMAL_UNIT as f64);
    } else {
        let bevel = (NORMAL_UNIT * NORMAL_UNIT + cosine) as f64 / NORMAL_UNIT as f64;
        clip_half_plane(&mut points, first + second, radius * bevel);
    }
    let mut shape = BezPath::new();
    if let Some((first, rest)) = points.split_first() {
        shape.move_to(origin + *first);
        for &p in rest {
            shape.line_to(origin + p);
        }
        shape.close_path();
    }
    shape
}

fn clip_half_plane(points: &mut Vec<Vec2>, normal: Vec2, limit: f64) {
    let before = core::mem::take(points);
    for (&a, &b) in before.iter().zip(before.iter().cycle().skip(1)) {
        let (da, db) = (normal.dot(a) - limit, normal.dot(b) - limit);
        if da <= 0.0 {
            points.push(a);
        }
        if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            points.push(a + (b - a) * (da / (da - db)));
        }
    }
}

fn within_subpixels(bounds: Rect) -> bool {
    bounds.left >= -32768 && bounds.right <= 32768
        && bounds.bottom >= -32768 && bounds.top <= 32768
}

fn prepare_figures<'a, I: Iterator<Item = &'a [Point]>>(
    vertices: &[Point], figures: impl Fn() -> I, correct_axis_edges: bool,
) -> Option<VectorPath> {
    if vertices.len() < 3 {
        return None;
    }
    let bounds = crate::point_bounds(vertices);
    // Keep the coordinates comfortably within the subpel precision of Vello.
    if !within_subpixels(bounds) {
        return None;
    }
    let exact_edges = correct_axis_edges || !figures().all(|figure| {
        figure.iter().zip(figure.iter().cycle().skip(1)).all(|(a, b)| a.x == b.x || a.y == b.y)
    });
    // GPI tests integer device coordinates while Vello centres each footprint
    // half a pel later. For slopes, centre the footprint on the GPI sample.
    let offset = if exact_edges { 0.5 } else { 0.0 };
    let coords = |p: &Point| (f64::from(p.x) + offset, f64::from(p.y) + offset);
    let mut geometry = BezPath::new();
    let mut edges = Vec::new();
    for figure in figures() {
        geometry.move_to(coords(&figure[0]));
        for p in &figure[1..] {
            geometry.line_to(coords(p));
        }
        geometry.close_path();
        if exact_edges {
            edges.extend(figure.iter().zip(figure.iter().cycle().skip(1)).map(|(&a, &b)| [a, b]));
        }
    }
    // Up to 32 orthogonal vertices give at most eight disjoint spans per
    // band. Check larger paths for the original region capacity error.
    let validate_region = vertices.len() > 32 || bounds.top - bounds.bottom > 1024;
    Some(VectorPath { geometry: Geometry::Outline(geometry), edges, validate_region })
}

/// Select the tile pels whose footprint can touch a path edge. Pad the band
/// to account for rounding the edge intersections to integer coordinates.
fn mark_edge_pels(edges: &[[Point; 2]], x: i32, y: i32, marked: &mut [bool]) {
    let (x, y) = (i64::from(x), i64::from(y));
    for &[a, b] in edges {
        let (a, b) = if a.y <= b.y { (a, b) } else { (b, a) };
        let (ax, ay, bx, by) = (i64::from(a.x), i64::from(a.y), i64::from(b.x), i64::from(b.y));
        let low = ay.max(y - 1);
        let high = by.min(y + 1);
        if low > high {
            continue;
        }
        let (start, end) = if ay == by {
            (ax, bx)
        } else {
            let project = |at| ax + (bx - ax) * (at - ay) / (by - ay);
            (project(low), project(high))
        };
        let left = (start.min(end) - 2 - x).max(0);
        let right = (start.max(end) + 3 - x).min(marked.len() as i64);
        if left < right {
            marked[left as usize..right as usize].fill(true);
        }
    }
}

pub(super) fn rasterize(
    path: &VectorPath, bounds: Rect, mode: FillMode, edge_rule: Option<&dcpu32_gdi::Region>,
    mut paint: impl FnMut(i32, i32),
) {
    rasterize_candidates(path, bounds, mode, edge_rule.is_some(), |point, edge| {
        if !edge || edge_rule.unwrap().contains(dcpu32_gdi::Point::new(point.x, point.y)) {
            paint(point.x, point.y);
        }
    });
}

pub(super) fn rasterize_candidates(
    path: &VectorPath, bounds: Rect, mode: FillMode, correct_edges: bool, mut paint: impl FnMut(Point, bool),
) {
    let result: Result<(), core::convert::Infallible> =
        try_rasterize_candidates(&mut Coverage::new(), path, bounds, mode, correct_edges, |point, edge| {
            paint(point, edge);
            Ok(())
        });
    match result { Ok(()) => (), Err(never) => match never {} }
}

pub(super) fn try_rasterize_candidates<E>(
    coverage: &mut Coverage, path: &VectorPath, bounds: Rect, mode: FillMode, correct_edges: bool,
    mut paint: impl FnMut(Point, bool) -> Result<(), E>,
) -> Result<(), E> {
    let fill = match mode {
        FillMode::Alternate => Fill::EvenOdd,
        FillMode::Winding => Fill::NonZero,
    };
    for tile in coverage_tiles(bounds) {
        let rows = tile.height() as u16;
        let cols = tile.width() as u16;
        let origin = [tile.left, tile.bottom];
        let size = [cols, rows];
        let pixmap = match &path.geometry {
            Geometry::Outline(geometry) => coverage.render(geometry, origin, size, fill),
            Geometry::Rectangles(rects) => {
                let rects = rects.iter().filter_map(|rect| tile.intersection(*rect)).map(|rect| {
                    VelloRect::new(f64::from(rect.left), f64::from(rect.bottom),
                        f64::from(rect.right), f64::from(rect.top))
                });
                coverage.render_rectangles(rects, origin, size)
            }
        };
        for (dy, row) in pixmap.data().chunks_exact(usize::from(cols)).enumerate() {
            let y = tile.bottom + dy as i32;
            let mut marked = [false; TILE_WIDTH as usize];
            if correct_edges {
                mark_edge_pels(&path.edges, tile.left, y, &mut marked[..row.len()]);
            }
            for (dx, pixel) in row.iter().enumerate() {
                if marked[dx] || pixel.a >= 128 {
                    paint(Point::new(tile.left + dx as i32, y), marked[dx])?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn coverage_bands(bounds: Rect) -> impl Iterator<Item = Rect> {
    (bounds.bottom..bounds.top).step_by(usize::from(TILE_HEIGHT)).map(move |y| {
        Rect::new(bounds.left, y, bounds.right, y.saturating_add(i32::from(TILE_HEIGHT)).min(bounds.top))
    })
}

pub(super) fn coverage_tiles(bounds: Rect) -> impl Iterator<Item = Rect> {
    coverage_bands(bounds).flat_map(|band| {
        (band.left..band.right).step_by(usize::from(TILE_WIDTH)).map(move |x| {
            Rect::new(x, band.bottom, x.saturating_add(i32::from(TILE_WIDTH)).min(band.right), band.top)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{super::LineJoin, *};

    #[test]
    fn character_edges_preserve_holes_mix_and_large_coordinate_clipping() {
        use crate::{Gpi, MixMode, Rgb};
        const WIDTH: usize = 160;
        const HEIGHT: usize = 40;
        for limit in [80, 150_000] {
            let mut pixels = [0; WIDTH * HEIGHT];
            let mut ps = Gpi::new(&mut pixels, WIDTH as u32, HEIGHT as u32, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
            let clip = Rect::new(4, 3, 157, 36);
            ps.set_clip(clip).unwrap();
            for vertices in [
                [(-limit, 5), (limit, 12), (limit, 38), (-limit, 29)],
                [(10, 14), (44, 13), (49, 25), (12, 22)],
                [(107, 17), (138, 13), (139, 27), (101, 28)],
            ] {
                let points = vertices.map(|(x, y)| Point::new(x, y));
                for (a, b) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
                    ps.path.line(points[0], a, b).unwrap();
                }
                ps.path.move_to();
            }
            ps.paint_character_path(&mut Coverage::new(), Rgb::WHITE, MixMode::Xor, Some(clip), true).unwrap();
            let mut spans = [(0, 0); super::super::LIMIT];
            for (row, pixels) in ps.pixels().chunks_exact(WIDTH).enumerate() {
                let y = (HEIGHT - 1 - row) as i32;
                let len = ps.path.character_spans(y, &mut spans);
                for (x, &pel) in pixels.iter().enumerate() {
                    let x = x as i32;
                    let expected = clip.contains(Point::new(x, y)) && (x ^ y) & 1 != 0
                        && spans[..len].iter().any(|&(left, right)| (left..=right).contains(&x));
                    assert_eq!(pel != 0, expected, "extent {limit}, ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn straight_strokes_preserve_endpoint_and_union_rules() {
        let mut path = Path::new();
        let edges = [
            (Point::new(-3, 10), Point::new(148, 10)),
            (Point::new(10, 43), Point::new(10, 2)),
            (Point::new(131, 18), Point::new(131, 18)),
            (Point::new(2, 10), Point::new(19, 10)),
        ];
        for (start, end) in edges {
            path.line(start, start, end).unwrap();
            path.move_to();
        }
        check_axis_strokes(&path, LineJoin::Bevel);
    }

    #[test]
    fn right_angle_miters_match_in_open_and_closed_figures() {
        let mut path = Path::new();
        for (points, closed) in [
            ([(20, 12), (21, 12), (21, 9), (24, 9), (24, 11)], false),
            ([(127, 29), (127, 37), (134, 37), (134, 29), (127, 29)], true),
        ] {
            let points = points.map(|(x, y)| Point::new(x, y));
            for edge in points.windows(2) {
                path.line(points[0], edge[0], edge[1]).unwrap();
            }
            if closed {
                path.flags[path.len - 1] = super::super::FIGURE_END_CLOSED;
            }
            path.move_to();
        }
        check_axis_strokes(&path, LineJoin::Mitre);
    }

    #[test]
    fn diagonal_strokes_match_integer_coverage_for_all_caps_and_joins() {
        let fixtures: &[(&[(i32, i32)], bool)] = &[
            (&[(-5, 6), (126, 35), (151, 16), (119, 18)], false),
            (&[(142, 41), (110, 31), (131, 0), (142, 41)], true),
            (&[(79, 10), (77, 12), (78, 10), (81, 3)], false),
            (&[(45, 37), (45, 37)], false),
            (&[(135, 8), (2, 43)], false),
            (&[(65, 16), (71, 13), (65, 16)], false),
        ];
        let mut path = Path::new();
        for &(vertices, closed) in fixtures {
            let points: Vec<_> = vertices.iter().map(|&(x, y)| Point::new(x, y)).collect();
            for edge in points.windows(2) {
                path.line(points[0], edge[0], edge[1]).unwrap();
            }
            if closed {
                path.flags[path.len - 1] = super::super::FIGURE_END_CLOSED;
            }
            path.move_to();
        }
        let bounds = Rect::new(-8, -8, 152, 49);
        for width in [1, 2, 3, 5, 8, 12, 21, 28] {
            for end in [LineEnd::Flat, LineEnd::Square, LineEnd::Round] {
                for join in [LineJoin::Bevel, LineJoin::Round, LineJoin::Mitre] {
                    let stroke = Stroke { diameter: width, end, join };
                    let vector = prepare_stroke(&path, stroke, bounds);
                    let mut actual = [[false; 160]; 57];
                    rasterize_candidates(&vector, bounds, FillMode::Winding, true, |point, edge| {
                        let pixel = &mut actual[(point.y + 8) as usize][(point.x + 8) as usize];
                        assert!(!*pixel);
                        *pixel = !edge || stroke.contains(&path, point);
                    });
                    for y in bounds.bottom..bounds.top {
                        for x in bounds.left..bounds.right {
                            assert_eq!(
                                actual[(y + 8) as usize][(x + 8) as usize],
                                stroke.contains(&path, Point::new(x, y)),
                                "width {width}, end {}, join {}, pel ({x}, {y})", end as i32, join as u16,
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn outlying_strokes_clip_the_outline_before_rasterization() {
        let cases = [
            (
                [Point::new(i32::MIN + 64, -1_000_000_010), Point::new(0, 17),
                    Point::new(i32::MAX - 64, 1_000_000_027)],
                Rect::new(-16, -12, 144, 60), 21, LineEnd::Square, LineJoin::Mitre,
            ),
            (
                [Point::new(-1_000_000_100, 11), Point::new(-999_999_980, 11), Point::new(-999_999_980, 11)],
                Rect::new(-16, -12, 144, 60), 2_000_000_000, LineEnd::Round, LineJoin::Round,
            ),
            (
                [Point::new(i32::MAX - 175, i32::MIN + 160), Point::new(i32::MAX - 77, i32::MIN + 221),
                    Point::new(i32::MAX - 18, i32::MIN + 198)],
                Rect::new(i32::MAX - 184, i32::MIN + 152, i32::MAX - 12, i32::MIN + 242),
                17, LineEnd::Round, LineJoin::Bevel,
            ),
        ];
        for (points, bounds, diameter, end, join) in cases {
            for vertices in [points, [points[2], points[1], points[0]]] {
                let mut path = Path::new();
                for edge in vertices.windows(2) {
                    path.line(vertices[0], edge[0], edge[1]).unwrap();
                }
                let stroke = Stroke { diameter, end, join };
                let prepared = prepare_stroke(&path, stroke, bounds);
                let Geometry::Outline(outline) = &prepared.geometry else { unreachable!() };
                let control = outline.control_box();
                assert!(control.width() <= f64::from(bounds.width()) + 8.001, "{control:?}");
                assert!(control.height() <= f64::from(bounds.height()) + 8.001, "{control:?}");
                let w = bounds.width() as usize;
                let index = |p: Point| (p.y - bounds.bottom) as usize * w + (p.x - bounds.left) as usize;
                let mut actual = alloc::vec![false; w * bounds.height() as usize];
                rasterize_candidates(&prepared, bounds, FillMode::Winding, true, |p, edge| {
                    actual[index(p)] = !edge || stroke.contains(&path, p);
                });
                assert!(actual.contains(&true));
                for y in bounds.bottom..bounds.top {
                    for x in bounds.left..bounds.right {
                        let point = Point::new(x, y);
                        assert_eq!(actual[index(point)], stroke.contains(&path, point),
                            "diameter {diameter}, sample {point:?}, outline {:?}",
                            outline.elements());
                    }
                }
            }
        }
    }

    fn check_axis_strokes(path: &Path, join: LineJoin) {
        let clip = Rect::new(0, 0, 150, 43);
        for width in 1..=8 {
            for end in [LineEnd::Flat, LineEnd::Square] {
                let stroke = Stroke { diameter: width, end, join };
                let bounds = stroke.bounds(path).intersection(clip).unwrap();
                let vector = prepare_axis_stroke(path, stroke, bounds).unwrap();
                let mut actual = [[false; 150]; 43];
                rasterize(&vector, bounds, FillMode::Winding, None, |x, y| {
                    let covered = &mut actual[y as usize][x as usize];
                    assert!(!*covered, "overlap at ({x}, {y})");
                    *covered = true;
                });
                for y in bounds.bottom..bounds.top {
                    for x in bounds.left..bounds.right {
                        assert_eq!(
                            actual[y as usize][x as usize],
                            stroke.contains(path, Point::new(x, y)),
                            "width {width}, end {}, pel ({x}, {y})", end as i32,
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn tiled_orthogonal_coverage_matches_gpi_regions() {
        let mut path = Path::new();
        let position = Point::default();
        for corners in [
            [(-12, -9), (178, -9), (178, 52), (-12, 52)],
            [(5, 6), (141, 6), (141, 42), (5, 42)],
            [(4, -7), (15, -7), (15, 5), (4, 5)],
        ] {
            let corners = corners.map(|(x, y)| Point::new(x, y));
            for (from, to) in corners.into_iter().zip(corners.into_iter().cycle().skip(1)) {
                path.line(position, from, to).unwrap();
            }
            path.move_to();
        }
        let bounds = Rect::new(-8, -8, 177, 52);
        check_coverage(&path, bounds);
    }

    #[test]
    fn sloping_coverage_preserves_gpi_edge_pels_across_tiles() {
        let mut path = Path::new();
        for points in [
            [(-12, -9), (178, 52), (-4, 51), (174, -2)],
            [(4, 18), (172, 20), (12, 21), (169, 23)],
            [(171, 13), (140, 41), (110, 30), (146, 12)],
        ] {
            let points = points.map(|(x, y)| Point::new(x, y));
            for (from, to) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
                path.line(Point::default(), from, to).unwrap();
            }
            path.move_to();
        }
        check_coverage(&path, Rect::new(-8, -8, 177, 52));
    }

    #[test]
    fn sloping_contour_crossings_match_at_integer_samples() {
        let mut seed = 0x7ab5_2961u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as i32
        };
        for _ in 0..48 {
            let mut path = Path::new();
            let points: [_; 7] = core::array::from_fn(|_| Point::new(next() % 37 - 8, next() % 38 - 9));
            for (from, to) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
                path.line(Point::default(), from, to).unwrap();
            }
            check_coverage(&path, Rect::new(0, 0, 25, 27));
        }
    }

    #[test]
    fn outlying_coordinates_rasterize_the_clipped_discrete_region() {
        let mut path = Path::new();
        let corners = [
            Point::new(-1_000_000, 1),
            Point::new(1_000_000, 1),
            Point::new(1_000_000, 6),
            Point::new(-1_000_000, 6),
        ];
        for (from, to) in corners.into_iter().zip(corners.into_iter().cycle().skip(1)) {
            path.line(Point::default(), from, to).unwrap();
        }
        let bounds = Rect::new(0, 0, 27, 8);
        assert!(prepare(&path).is_none());
        check_coverage(&path, bounds);
    }

    fn check_coverage(path: &Path, bounds: Rect) {
        let width = (bounds.right - bounds.left) as usize;
        for mode in [FillMode::Alternate, FillMode::Winding] {
            let mut actual = vec![false; width * (bounds.top - bounds.bottom) as usize];
            let legacy = path.interior(mode).unwrap();
            let shape = prepare(path).unwrap_or_else(|| {
                VectorPath::from_rects(legacy.rectangles().iter().copied().map(Rect::from), bounds)
            });
            let edge_rule = shape.needs_edge_rule().then_some(&legacy);
            rasterize(&shape, bounds, mode, edge_rule, |x, y| {
                let bit = &mut actual[(y - bounds.bottom) as usize * width + (x - bounds.left) as usize];
                assert!(!*bit);
                *bit = true;
            });
            for y in bounds.bottom..bounds.top {
                for x in bounds.left..bounds.right {
                    assert_eq!(
                        actual[(y - bounds.bottom) as usize * width + (x - bounds.left) as usize],
                        legacy.contains(dcpu32_gdi::Point::new(x, y)),
                        "coverage differs at ({x}, {y})",
                    );
                }
            }
        }
    }
}
